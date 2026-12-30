import { expect, test } from "bun:test";
import { Box3, Group, Matrix4, Mesh, ObjectLoader, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { makers, type Link } from "./figures/bodies";
import { QUAD_ARM } from "./figures/quad-arm";
import { MOBILE_JAWS } from "./figures/mobile-arm";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { CommissaryFleetController, manifestFromKitchenFiles, optimusDockPosture, projectFleetMotion } from "./kitchen/lie_fleet";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { clearOfPickupStation, MealWorkcell } from "./kitchen/meal_workcell";
import { type MovingFixtures, SERVICE_GRASP, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { GraspContacts, GRASP_SURFACE_TOLERANCE_M, type GraspPairAudit, PAD_GIVE_M } from "./kitchen/meal_grasp_contacts";
import { MealProps, type PhysicalProp } from "./kitchen/meal_props";
import { KitchenMealService, minestroneIngredients } from "./kitchen/meal_service";
import { dockedChassisFootprint, KitchenWalkMap } from "./kitchen/meal_navigation";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { mealStations } from "./kitchen/meal_service";
import { DelayedWorldPhysics } from "./kitchen/shift_record";
import { bumperContact } from "./kitchen/safety_labels";
import { HANDLE_TOLERANCE_M } from "./kitchen/work_grip";
import { WorldFleet } from "./kitchen/world_fleet";
import { parseFloorZones } from "./kitchen/floor_zones";
import { worldRobotModels } from "./kitchen/world_models";
import { handModel } from "./kitchen/staff_hand_contacts";
import {
  type AgentProposal,
  type AgentResolution,
  articulatedRobotDef,
  bodyLinkShapeIndices,
  bodyLinkShapes,
  composePose,
  interpolatePose,
  invertPose,
  kitchenLocalPoseFromThreeMatrix,
  planarPose,
  poseFromThreeMatrix,
  type RigidPose,
  type SolidShape,
  solidGap,
  SpatialContactWorld,
  staffProposal,
  type Vec3,
  vesselAgentDef,
} from "./kitchen/spatial_contacts";

const dir = new URL("../static/kitchen/", import.meta.url);
const asset = (path: string) => Bun.file(new URL(path, dir));
const loader = new GLTFLoader();
const model = async (path: string) => (await loader.parseAsync(await asset(path).arrayBuffer(), "")).scene;
const scene = await asset("assets/commissary_catering_3200.scene3d.v1.json").json();
const props = await MealProps.load(mealStations(scene.fixtures), (id) => model("meal/" + id + ".glb"));
// The recorded wet wrist and blade strikes involved the original 300 × 220 mm carrier.
// Preserve its unscaled drawn meshes and welded handles in their recorded link frames.
const archivedRawTray = await Bun.file(new URL("./kitchen/testdata/recorded-wide-produce.json", import.meta.url)).json();
const recordedWideProduce = () => new ObjectLoader().parse(archivedRawTray);
// The service's base tray, with the handling bar, brackets and cook bail meal_props builds on it.
const tray = props.cargo.get("base")!;
tray.removeFromParent();
tray.position.set(0, 0, 0);
tray.rotation.set(0, 0, 0);
tray.updateMatrixWorld(true);
const anchor = tray.getObjectByName("meal_grip")!.getWorldPosition(new Vector3());
const STEP_S = 1 / 30;
const idleCamera = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};

test("the P50 carries the bean tray on its own knob with the working forearm outside the welded bracket", () => {
  const cook = "chef-prep", id = "beans", fleet = new KitchenCadFleet();
  const carrier = props.cargo.get(id)!, parts = visibleSolids(carrier), identity = planarPose(0,0,0);
  const arm: SolidShape = {kind:"capsule", a:[0,0,-.132000064925], b:[0,0,.132000064925], r:.044};
  // Accepted 30 Hz pantry carry, expressed in the steel vessel's frame.
  const poses: Record<string,RigidPose> = {
    forearm_R:{p:[-.418616626,-.190622448,.011795902],q:[-.440473658,.274219332,-.618706249,.589906172]},
    hand_R:{p:[-.303964674,-.166815731,.072723624],q:[-.624492407,-.562177543,.397646121,.368569133]},
  };
  const bones = handModel("p50").bones.filter(bone => bone.name.endsWith("_R"));
  for (const bone of bones) {
    if (bone.name !== "hand_R") poses[bone.name] = composePose(poses[bone.parent]!, {p:bone.origin, q:bone.angles.tool!});
  }
  const contacts = new ServiceContacts(new Group()), world = contacts.world;
  world.registerAgent({id:cook,kind:"human",links:[
    {id:"forearm_R",shapes:[arm]},
    ...bones.map(bone=>({id:bone.name, shapes:[{kind:"hull" as const,points:bone.vertices}]})),
  ]});
  world.registerAgent(vesselAgentDef(id,[0,0,0],parts));
  world.setAgentPose(cook,identity,poses);
  world.setAgentPose(id,identity);
  contacts.grasp.measure(id,carrier);
  contacts.grasp.update(new Map([[cook,id]]),new Map([[id,cook]]),fleet);
  const pads = contacts.grasp.pinchWitnesses(cook,id,fleet,0);
  expect(pads).not.toBeNull();
  expect(contacts.grasp.handleOf(id,"staff")).toEqual([pads!.index.b.shape!]);
  expect(pads!.thumb.b.shape).toBe(pads!.index.b.shape);
  for (const pad of [pads!.thumb,pads!.index]) {
    expect(pad.gap_m).toBeLessThan(-.0001);
    expect(pad.gap_m).toBeGreaterThan(-contacts.grasp.give);
  }
  const measured = contacts.grasp.observe();
  expect(measured.length).toBeGreaterThanOrEqual(2);
  expect(measured.every(row=>row.enforced && row.kind==="pad-on-handle")).toBe(true);
  expect(Math.min(...parts.map(s=>solidGap(arm,poses.forearm_R!,s,identity).gap))).toBeGreaterThan(.015);

  // The base tray retains the original bean carrier's 24 mm bail and its two welded struts.
  // From the old ordinary pantry turn the same P50 forearm crossed its near strut.
  const oldArm: RigidPose = {p:[-.279923916,-.145171831,-.044693552],q:[-.317946963,.181804321,-.651714390,.664172622]};
  const originalStrut = visibleSolids(tray)[11]!;
  expect(solidGap(arm,oldArm,originalStrut,identity).gap).toBeCloseTo(-.00880464,7);
});

test("turning the P95 wrist on the pantry withdrawal retains both pads on the bean knob", () => {
  // These are the fourth and fifth loaded frames at 30 Hz, just after lifting from the pantry.
  const worker = "chef-line", id = "beans", link = "hand_R", yaw = Math.PI / 2;
  const from: RigidPose = {p: [11.323401501, 2.058174735, .974595046],
    q: [.049979136, -.462429761, .856631764, -.223255061]};
  const to: RigidPose = {p: [11.322146273, 2.017368163, .979288758],
    q: [.070290078, -.442977010, .871024314, -.200367956]};
  const prior = planarPose(11.1095, 2.382966720, yaw, .796651892);
  const old = planarPose(11.1095, 2.342511353, yaw, .799069379);
  const pinch = {from: planarPose(11.251248547, 2.153752578, yaw, .951064471),
    to: planarPose(11.251248547, 2.113297211, yaw, .953481957)};
  const root = planarPose(11.249689136, 1.740726704, yaw);
  const rig = handModel("p95").bones.filter(bone => bone.name.endsWith("_R"));
  const digits = (hand: RigidPose) => {
    const poses: Record<string, RigidPose> = {[link]: hand};
    for (const b of rig) if (b.name !== link) {
      poses[b.name] = composePose(poses[b.parent]!, {p: b.origin, q: b.angles.tool!});
    }
    return poses;
  };
  const start = digits(from), end = digits(to), fleet = new KitchenCadFleet();
  const mesh = props.cargo.get(id)!.clone(true);
  mesh.position.set(prior.p[0], prior.p[2], -prior.p[1]);
  mesh.rotation.set(0, yaw, 0);
  mesh.updateMatrixWorld(true);
  const contacts = new ServiceContacts(new Group()), world = contacts.world;
  world.registerAgent({id: worker, kind: "human", links: rig.map(b => ({
    id: b.name, shapes: [{kind: "hull", points: b.vertices}],
  }))});
  contacts["staffPresets"].set(worker, "p95");
  const intent = new Map([[worker, id]]);
  contacts["props"]([{id, mesh, holder: null}], [], intent, fleet);
  const knob = contacts.grasp.handleOf(id, "staff")[0]!;
  const knobShape = visibleSolids(mesh)[knob]!;
  const thumb = rig.find(b => b.name === "thumb_02_R")!;
  const tip: SolidShape = {kind: "hull", points: thumb.vertices};
  // Moving the steel with just the pinch socket and body yaw lifts it off the thumb.
  expect(solidGap(tip, start[thumb.name]!, knobShape, prior).gap).toBeCloseTo(-.000112476, 7);
  expect(solidGap(tip, end[thumb.name]!, knobShape, old).gap).toBeCloseTo(.000027904, 7);
  world.setAgentPose(worker, root, start);
  expect(contacts.grasp.opposedPinch(worker, id, fleet)).toBe(true);
  const proposal: AgentProposal = {id: worker, root: {from: root, to: root},
    links: Object.fromEntries(rig.map(b => [b.name, {from: start[b.name]!, to: end[b.name]!}]))};
  contacts["nextGrips"].set(worker, pinch);
  contacts["props"]([{id, mesh, holder: worker}], [proposal], intent, fleet);
  const admitted = world.resolve([proposal]).agents.get(worker)!;
  expect(admitted.fraction).toBe(1);
  expect(admitted.carried[id]!.q).toEqual(prior.q);
  const pads = contacts.grasp.pinchWitnesses(worker, id, fleet, 0)!;
  for (const pad of [pads.thumb, pads.index]) {
    expect(pad.b.shape).toBe(knob);
    expect(pad.gap_m).toBeLessThan(0);
    expect(pad.gap_m).toBeGreaterThan(-PAD_GIVE_M);
  }
});

test.each([30, 32])("the P50 cook clears the washed tray weld and lifts with both pads at %i Hz", async hz => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  batch.scaleLabour(1.0442641247285405);
  cell.start(batch.mode, batch.menu, batch);
  for (const peer of [...controller.robots]) if (peer.id !== "g1-01") controller.removeRobot(peer.id);
  controller.useWorldPhysics(new WorldFleet(bindings, worldRobotModels(), fixtures));

  // World 124 after Optimus withdrew. Replay the planted cook and the settled
  // tray. A second cook blocking elsewhere in the room can exhaust the contact
  // refits, so even a short thumb clip on this reach matters.
  const worker = "chef-prep", crew = new KitchenStaffCrew(cell["rigs"]);
  const at = {x: 2.0715873087561807, y: 18.39695159932319, yaw: Math.PI / 2};
  crew.dispatch({staff_id: worker, preset: "p50", seq: 1, at, goal: at, activity: "walk"});
  cell["crew"] = crew;
  cell["people"] = crew.frames();
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  batch.lots.produce.at = "sink";
  batch.assignments.set(worker, {id: "board", worker, phase: "collect", station: "sink", progress: 0});
  const pose = new Matrix4().fromArray([
    -.005936600641245741, -.002843209743344982, -.9999783362309315, 0,
    .0006331940369423417, .9999957467668745, -.0028470183477849464, 0,
    .999982177760253, -.0006500819305220035, -.0059347750880439885, 0,
    2.088183887719836, .9265788111255704, -18.926598339042965, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(pose)});
  localProps.update(batch);
  cell["produceExit"] = {worker: "optimus-01", attitude: new Quaternion(), retreat: new Vector3(-.06, .16, -.02)};
  const tray = localProps.cargo.get("produce")!, origin = tray.getWorldPosition(new Vector3()), point = new Vector3();
  let packet = controller.snapshot(), held = 0, travel = 0;
  try {
    for (let tick = 0; tick < 15 * hz; tick++) {
      cell.beforeStep(1 / hz, packet);
      packet = controller.step(1 / hz, idleCamera);
      cell.afterStep(packet);
      const motion = contacts.last!.agents.get(worker)!;
      if (!tick) expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
      if (!motion.carried.produce) {
        expect(motion.fraction).toBe(1);
        continue;
      }
      expect(batch.lots.produce.holder).toBe(worker);
      expect(contacts.grasp.opposedPinch(worker, "produce", cadFleet)).toBe(true);
      held++;
      travel = origin.distanceTo(tray.getWorldPosition(point));
      if (travel > .25) break;
    }
    expect(held).toBeGreaterThan(0);
    expect(travel).toBeGreaterThan(.25);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 65_000);

test("the P95 sink approach seats both pads and blocks thumb overtravel on the rising stroke", async () => {
  const worker = "chef-prep", id = "produce", fleet = new KitchenCadFleet();
  const manifest = parseStaffManifest(await asset("staff/staff_rig_manifest.json").json());
  const tray = props.cargo.get(id)!.clone(true);
  props["seat"](tray, id, "sink", "cook");
  const knob = tray.getObjectByName("meal_grip_cook")!.getWorldPosition(new Vector3());
  const rig = handModel("p95").bones.filter(b => b.name.endsWith("_R"));
  const sweep = (direction: Vector3) => {
    const crew = new KitchenStaffCrew(manifest);
    const goal = { x: knob.x - crew.rig("p95").profile.breadth / 2, y: -knob.z - .51, yaw: Math.PI / 2 };
    const root = planarPose(goal.x, goal.y, goal.yaw);
    const contacts = new ServiceContacts(new Group()), world = contacts.world;
    world.registerAgent({ id: worker, kind: "human", links: rig.map(b => ({
      id: b.name, shapes: [{ kind: "hull", points: b.vertices }],
    })) });
    contacts["staffPresets"].set(worker, "p95");
    contacts["props"]([{ id, mesh: tray, holder: null }], [], new Map([[worker, id]]), fleet);
    const out = direction.normalize().applyQuaternion(tray.getWorldQuaternion(new Quaternion()));
    // Advance the real glove from the last 32 mm waypoint in 1 mm steps.
    for (let mm = 32; mm >= 0; --mm) {
      const point = knob.clone().addScaledVector(out, mm / 1000);
      crew.dispatch({ staff_id: worker, preset: "p95", seq: 33 - mm, at: goal, goal, activity: "prep",
        gesture: "touch", work_point: { x: point.x, y: -point.z, z: point.y } });
      if (mm === 32) {
        for (let tick = 0; tick < 60; ++tick) crew.step(STEP_S);
      }
      const motion = crew.propose(STEP_S)[0]!;
      const hand = motion.hands!;
      if (mm === 32) world.setAgentPose(worker, root, hand.from);
      const links = Object.fromEntries(rig.map(({ name }) => [name, { from: hand.from[name]!, to: hand.to[name]! }]));
      const accepted = world.resolve([{ id: worker, root: { from: root, to: root }, links }]).agents.get(worker)!;
      crew.commit(worker, motion.to, accepted.fraction);
      if (accepted.fraction < 1) return { contacts, stop: accepted };
    }
    return { contacts, stop: undefined };
  };
  const rising = sweep(new Vector3(-1, -Math.tan(Math.PI / 12), 0));
  const strike = rising.stop?.contacts.find(c => c.a.link === "thumb_03_R");
  expect(strike, JSON.stringify(rising.stop?.contacts)).toMatchObject({ compliant: true });
  expect(strike!.gap_m).toBeGreaterThanOrEqual(-PAD_GIVE_M - GRASP_SURFACE_TOLERANCE_M);
  expect(strike!.gap_m).toBeLessThan(-.001);
  expect(rising.contacts.grasp.opposedPinch(worker, id, fleet)).toBe(false);
  const level = sweep(new Vector3(-1, 0, -.08));
  expect(level.stop).toBeUndefined();
  const pads = level.contacts.grasp.pinchWitnesses(worker, id, fleet, 0);
  expect(pads).not.toBeNull();
  for (const pad of [pads!.thumb, pads!.index]) {
    expect(pad.gap_m).toBeLessThan(0);
    expect(pad.gap_m).toBeGreaterThan(-PAD_GIVE_M);
  }
});

test("the handle takes load only when both opposed linings touch the steel", () => {
  const world = new SpatialContactWorld({skin_m: .0015});
  const grasp = new GraspContacts(world, SERVICE_GRASP);
  const index = "right.hand.index.pip", thumb = "right.hand.thumb.ip";
  const fingers: Link[] = [index, thumb].map(name => ({
    name, parent: -1, joint: "fixed", at: [0, 0, 0],
    parts: [{s: "ball", d: [.010, .010, .010], p: [0, 0, 0], m: "knit"}],
  }));
  const fleet = {visuals: new Map([["robot", {archetypeId: "optimus", posed: fingers.map(link => ({link}))}]]),
    saveWorkGrip: () => ({hand: 0, activeMask: 1})};
  const at = (x: number): RigidPose => ({p: [x, 0, 0], q: [0, 0, 0, 1]});
  world.registerAgent({id: "robot", kind: "robot", links: fingers.map(link => ({id: link.name, shapes: bodyLinkShapes(link)}))});
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], [{kind: "sphere", c: [0, 0, 0], r: .012}]));
  world.detachVessel("produce", at(0));
  const bar = new Group(), grip = new Group();
  grip.name = "meal_grip";
  bar.add(grip);
  expect(grasp.measure("produce", bar)).toEqual([0]);
  const place = (indexX: number, thumbX: number) =>
    world.setAgentPose("robot", at(0), {[index]: at(indexX), [thumb]: at(thumbX)});
  place(-.021, .02230);
  const near = grasp.pinchWitnesses("robot", "produce", fleet, world.skin)!;
  expect(near.index.gap_m).toBeCloseTo(-.001, 7);
  expect(near.thumb.gap_m).toBeCloseTo(.00030, 7);
  expect(grasp.opposedPinch("robot", "produce", fleet)).toBe(false);
  place(-.021, .0218);
  expect(grasp.opposedPinch("robot", "produce", fleet)).toBe(true);
  place(-.021, -.0218);
  expect(grasp.opposedPinch("robot", "produce", fleet)).toBe(false);
  place(-.019, .0218);
  expect(grasp.opposedPinch("robot", "produce", fleet)).toBe(false);
});

test("the rigid fingertip can approach a handle inside the aisle margin but cannot cross it", () => {
  const root: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
  const at = (x: number): RigidPose => ({p: [x, 0, 0], q: root.q});
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const fingertip = {agent: "robot", link: "distal-shell"}, bar = {agent: "produce", shape: [0]};
  world.registerAgent({id: "robot", kind: "robot", links: [{id: fingertip.link, shapes: [{kind: "sphere", c: [0, 0, 0], r: .01}]}]});
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], [{kind: "sphere", c: [0, 0, 0], r: .012}]));
  world.detachVessel("produce", root);
  const approach = (from: number, to: number) => {
    world.setAgentPose("robot", root, {[fingertip.link]: at(from)});
    return world.resolve([{id: "robot", root: {from: root, to: root},
      links: {[fingertip.link]: {from: at(from), to: at(to)}}}]).agents.get("robot")!;
  };
  expect(approach(.028, .0226).fraction).toBeLessThan(1);
  const finish = world.allowSurfaceContact(fingertip, bar);
  expect(approach(.028, .0226).fraction).toBe(1);
  const strike = approach(.0226, -.030);
  expect(strike.fraction).toBeLessThan(1);
  expect(strike.contacts.length).toBeGreaterThan(0);
  expect(strike.touches).toHaveLength(0);
  expect(strike.contacts.every(c => !c.compliant && c.gap_m >= -1e-6)).toBe(true);
  const stopped = strike.links[fingertip.link]!.p[0];
  expect(stopped).toBeGreaterThanOrEqual(.022 - 1e-6);
  expect(stopped).toBeLessThan(.0226);
  expect(approach(stopped, .04).fraction).toBe(1);
  finish();
  expect(approach(.028, .0226).fraction).toBeLessThan(1);
});

test("the working index presses the exposed knobs and both kitchen-lab hand sizes can operate the rinse paddle", () => {
  const worker = "cook", fleet = { visuals: new Map(), saveWorkGrip: () => undefined };
  const rest: RigidPose = { p: [0, 0, 0], q: [0, 0, 0, 1] };
  for (const [prop,preset] of [["board-brush","p05"],["board-brush","p50"],["pasta-filler","p05"],["pasta-filler","p50"],["rinse-sprayer","p50"],["rinse-sprayer","p95"]] as const) {
    const mesh = (prop==="rinse-sprayer"?props.rinse.trigger:props.root.getObjectByName(prop)!).clone(true);
    mesh.position.set(0, 0, 0); mesh.quaternion.identity(); mesh.updateMatrixWorld(true);
    const knob = mesh.getObjectByName("control_touch")!.parent!;
    const toward = (link: string, which: "knob" | "steel", miss = false) => {
      const world = new SpatialContactWorld({skin_m:.0015,slideIterations:0}), grasp = new GraspContacts(world, SERVICE_GRASP);
      world.registerAgent(vesselAgentDef(prop, [0, 0, 0], visibleSolids(mesh)));
      world.detachVessel(prop, rest);
      const handles = grasp.measure(prop, mesh);
      const finger = handModel(preset).bones.find(bone => bone.name === link)!;
      world.registerAgent({id: worker, kind: "human", links: [{id: link, shapes: [{kind: "hull", points: finger.vertices}]}]});
      const centre = new Vector3();
      for (const v of finger.vertices) centre.add(new Vector3(...v));
      centre.divideScalar(finger.vertices.length);
      const part = which === "knob" ? knob : mesh.children[0]!;
      const at = prop==="rinse-sprayer" && which==="steel"
        ? part.localToWorld(new Vector3(0,-.35,0)) : part.getWorldPosition(new Vector3());
      // Cross the steel pivot from its side, behind the knob exposed at the end of the paddle.
      const axis = prop==="rinse-sprayer" && which==="steel" ? 1 : 0;
      const end: Vec3 = [at.x - centre.x, -at.z - centre.y, at.y - centre.z];
      const start: RigidPose = {p:[...end],q:rest.q}, to: RigidPose = {p:[...end],q:rest.q};
      start.p[axis]-=.16;
      if(miss)to.p[axis]-=.08;
      world.setAgentPose(worker, rest, {[link]: start});
      grasp.update(new Map([[worker,prop]]), new Map([[prop,null]]), fleet);
      grasp.observe();
      expect(grasp.staffControlContact(worker, prop)).toBeUndefined();
      let from = start, result: AgentResolution, travel: number;
      // Advance at fingertip speed. A large swept proposal can hit the knob while its accepted skin is still clear.
      do {
        const next: RigidPose = {p:[...end],q:rest.q};
        next.p[axis]=Math.min(to.p[axis],from.p[axis]+.002);
        result = world.resolve([{id:worker,root:{from:rest,to:rest},links:{[link]:{from,to:next}}}]).agents.get(worker)!;
        travel = result.links[link]!.p[axis] - from.p[axis];
        from = result.links[link]!;
      } while (travel > 1e-8 && from.p[axis] < to.p[axis] - 1e-9);
      grasp.observe();
      return {result, handles, touch:grasp.staffControlContact(worker, prop)};
    };
    const press = toward("index_03_R", "knob");
    expect(press.handles).toHaveLength(1);
    expect(press.touch?.a.link).toBe("index_03_R");
    expect(press.handles).toContain(press.touch!.b.shape!);
    expect(press.touch!.gap_m).toBeGreaterThanOrEqual(-PAD_GIVE_M-1e-6);
    expect(press.touch!.gap_m).toBeLessThan(-0.001);
    expect(press.result.contacts[0]!.gap_m).toBeCloseTo(-PAD_GIVE_M, 6);
    expect(press.result.fraction).toBeLessThan(1);
    const knuckle = toward("index_01_R","knob");
    expect(knuckle.touch).toBeUndefined();
    expect(knuckle.result.contacts.some(c => c.compliant)).toBe(true);
    if (prop === "board-brush" || prop === "pasta-filler") {
      // The P05 glove used to catch the brush with the middle knuckle and the valve with the ring finger.
      const strike = toward(prop === "board-brush" ? "middle_01_R" : "ring_02_R", "knob");
      expect(strike.touch).toBeUndefined();
      expect(strike.result.fraction).toBeLessThan(1);
      expect(strike.result.contacts.some(c => strike.handles.includes(c.b.shape!))).toBe(true);
      expect(strike.result.contacts.every(c => !c.compliant && c.gap_m >= 0)).toBe(true);
      if (prop === "pasta-filler") {
        props.pastaFiller.advance(STEP_S, strike.touch, minestroneIngredients.pastaWaterKg);
        expect(props.pastaFiller.snapshot()).toMatchObject({ valveTravelM: 0, drawnKg: 0, flowKgS: 0 });
      }
    }
    const idle = toward("index_03_L", "knob"), palm = toward("hand_R", "knob");
    for (const blocked of [idle,palm,toward("index_03_R","steel")]) {
      expect(blocked.touch).toBeUndefined();
      expect(blocked.result.fraction).toBeLessThan(1);
      expect(blocked.result.contacts.every(c => !c.compliant && c.gap_m >= 0)).toBe(true);
    }
    const miss = toward("index_03_R", "knob", true);
    expect(miss.touch).toBeUndefined();
    expect(miss.result.fraction).toBe(1);
    mesh.getObjectByName("control_touch")!.name="unmeasured";
    const missing = toward("index_03_R","knob");
    expect(missing.handles).toHaveLength(0);
    expect(missing.touch).toBeUndefined();
    expect(missing.result.fraction).toBeLessThan(1);
    expect(missing.result.contacts.every(c => !c.compliant && c.gap_m >= 0)).toBe(true);
  }
});

test("the actual Optimus index lifts the registered rinse paddle against its spring; steel can block both strokes", async () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const cad = new KitchenCadFleet(), packet = controller.snapshot();
  cad.sync(packet.robots, id, null, false);
  const digit = cad.visuals.get(id)!.posed.find(p => p.link.name==="right.hand.index.pip")!.link;
  const shapes = bodyLinkShapes(digit), pad = shapes[2]!;
  if (pad.kind !== "ellipsoid") throw new Error("Missing Optimus knit fingertip");
  const q = new Quaternion().setFromAxisAngle(new Vector3(0,0,1),Math.PI/2);
  if(pad.c[2]<0)q.multiply(new Quaternion().setFromAxisAngle(new Vector3(1,0,0),Math.PI));
  const padOffset = new Vector3(...pad.c).applyQuaternion(q);
  const rinse = props.rinse;
  thermal.initSync({module:await asset("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const b = new KitchenMealService(mealStations(scene.fixtures),measureKitchenLab(thermal),"hybrid");
  const hardware=props.physical(b).filter(p=>p.id==="rinse-supply" || p.id==="rinse-sprayer");
  const c = new ServiceContacts(new Group()), world=c.world;
  // Register the original supply, actual separate hinged solid and measured grip through production.
  const empty = {...packet,robots:[]};
  rinse.reset();props.root.updateMatrixWorld(true);
  c.resolve(cad,empty,empty,[],()=>{},hardware,new Map(),STEP_S,[]);
  expect(c.grasp.handleOf("rinse-sprayer")).toEqual([1]);
  expect(world.fixtureSolids("vessel:rinse-supply").some(s=>s.mount!==undefined)).toBe(true);
  expect(world.fixtureSolids("vessel:rinse-sprayer")).toHaveLength(0);
  world.registerAgent({id,kind:"robot",links:[{id:digit.name,shapes}]});
  const centre=rinse.lever.getWorldPosition(new Vector3()), radius=new Box3().setFromObject(rinse.lever,true).max.y-centre.y;
  const fingerPose=(height:number):RigidPose=>({p:[centre.x-padOffset.x,-centre.z-padOffset.y,height-padOffset.z],q:q.toArray()});
  let from=fingerPose(centre.y-.038);
  // Command the 6.3 mm physical stroke plus pad compression against the spring at its stop.
  const pressedHeight=centre.y-radius-pad.half[2]+.0064+.0015;
  let targetHeight=pressedHeight;
  world.setAgentPose(id,from,{[digit.name]:from});
  c.grasp.update(new Map([[id,"rinse-sprayer"]]),new Map([["rinse-sprayer",null]]),cad);
  let peakCompression=0, deepestHardGap=0, touched=false;
  function step() {
    const touch=c.grasp.robotRinseContact(id);
    if(touch){touched=true;peakCompression=Math.max(peakCompression,-touch.gap_m);}
    rinse.request(STEP_S,touch);
    const to=fingerPose(Math.min(targetHeight,from.p[2]+padOffset.z+.0004)),root=rinse.motion();
    const result=world.resolve([{id,root:{from,to},links:{[digit.name]:{from,to}}},
      {id:"rinse-sprayer",root,links:{body:root}}]);
    const paddle=result.agents.get("rinse-sprayer")!;
    rinse.accept(paddle.fraction);
    from=result.agents.get(id)!.links[digit.name]!;
    const drawn=kitchenLocalPoseFromThreeMatrix(rinse.trigger.matrixWorld);
    expect(Math.abs(drawn.q.reduce((sum,x,i)=>sum+x*paddle.root.q[i]!,0))).toBeCloseTo(1,10);
    const observed=c.grasp.observe();
    for(const sample of observed) {
      if(sample.kind!=="pad-on-handle")deepestHardGap=Math.min(deepestHardGap,sample.contact.gap_m);
    }
    return paddle;
  }
  for(let i=0;i<180;i++)step();
  expect(touched).toBe(true);expect(peakCompression).toBeGreaterThan(.0001);
  expect(peakCompression).toBeLessThanOrEqual(PAD_GIVE_M+1e-6);expect(deepestHardGap).toBe(0);
  expect(rinse.angle).toBeCloseTo(.15,6);expect(rinse.flowFraction).toBe(1);
  const lifted=rinse.lever.getWorldPosition(new Vector3());
  expect(lifted.y-centre.y).toBeGreaterThan(.006);expect(lifted.y-centre.y).toBeLessThan(.0065);
  // A piece of steel crossing the return stroke after the finger withdraws must hold the valve open.
  targetHeight=centre.y-.045;
  step();
  const stopTop=lifted.y-radius-.002;
  world.addFixture("steel below",[{shape:{kind:"box",c:[centre.x,-centre.z,stopTop-.001],half:[.025,.023,.001]}}]);
  for(let i=0;i<20;i++)step();
  expect(c.grasp.robotRinseContact(id)).toBeUndefined();
  expect(rinse.angle).toBeGreaterThan(.03);expect(rinse.flowFraction).toBeGreaterThan(0);
  const below=world.gapsBetween({agent:"rinse-sprayer"},{fixture:"steel below"},.002);
  expect(below.length).toBeGreaterThan(0);expect(below.every(c=>c.gap_m>=-1e-7)).toBe(true);
  world.removeFixture("steel below");
  for(let i=0;i<20;i++)step();
  expect(rinse.angle).toBeCloseTo(0,9);expect(rinse.flowFraction).toBe(0);
  const stopBottom=centre.y+radius+.003;
  world.addFixture("steel above",[{shape:{kind:"box",c:[centre.x,-centre.z,stopBottom+.001],half:[.025,.023,.001]}}]);
  targetHeight=pressedHeight;
  let blocked=false;
  for(let i=0;i<160;i++)blocked=step().contacts.some(c=>c.b.fixture==="steel above")||blocked;
  expect(blocked).toBe(true);expect(rinse.angle).toBeGreaterThan(.01);expect(rinse.angle).toBeLessThan(.13);
  const above=world.gapsBetween({agent:"rinse-sprayer"},{fixture:"steel above"},.002);
  expect(above.length).toBeGreaterThan(0);expect(above.every(c=>c.gap_m>=-1e-7)).toBe(true);
  expect(deepestHardGap).toBe(0);
  rinse.reset();
});

async function fittedWorkcell(cooler: boolean | "cold-start" = false) {
  await initKitchenWasm();
  thermal.initSync({module: await asset("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  let lab = measureKitchenLab(thermal);
  const stations = mealStations(scene.fixtures);
  const room = new Scene(), fixtures = await model("assets/commissary_catering_3200.glb");
  const {installEquipmentContacts} = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  installEquipmentContacts(fixtures, scene, await model("fixtures/equipment_contacts.glb"));
  room.add(fixtures);
  const people = parseStaffManifest(await asset("staff/staff_rig_manifest.json").json());
  const map = manifestFromKitchenFiles(await asset("assets/commissary_catering_3200.site_metadata.json").json(), scene);
  const localProps = await MealProps.load(stations, id => model("meal/" + id + ".glb"));
  const controller = new CommissaryFleetController(map, "service"), cadFleet = new KitchenCadFleet();
  room.add(cadFleet.group);
  let movers: MovingFixtures | undefined;
  let equipment: Group | undefined;
  if (cooler) {
    const {createKitchenMovers, addRichKitchenProps} = await import(new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href);
    const cold = await import(new URL("../static/kitchen/twin/frob_kitchen_cold.js", import.meta.url).href);
    const range = await import(new URL("../static/kitchen/twin/frob_kitchen_twin.js", import.meta.url).href);
    cold.initSync({module: await asset("twin/frob_kitchen_cold_bg.wasm").arrayBuffer()});
    range.initSync({module: await asset("twin/frob_kitchen_twin_bg.wasm").arrayBuffer()});
    lab = withColdChain(withRangeBurners(lab, range), cold);
    const doors: MovingFixtures = createKitchenMovers(fixtures, scene);
    if (cooler === "cold-start") {
      room.add(doors.rack);
      const shell = scene.room_shell;
      equipment = addRichKitchenProps(room, shell.width_m, shell.depth_m, shell.ceiling_height_m);
    } else {
      const empty = controller.snapshot();
      for (let i = 0; i < 180; i++) doors.updateHazards(empty, 1 / 30, ["walkin_door"]);
    }
    movers = doors;
  }
  const contacts = new ServiceContacts(fixtures, movers, equipment, cooler ? scene.fixtures : undefined);
  const cell = new MealWorkcell({scene: room, manifest: scene, controller, cadFleet, contacts}, stations, people, lab, localProps);
  return {lab, stations, controller, cadFleet, contacts, cell, localProps};
}

test.each([30, 32])("a loaded arm dog yields across the range without a quarter turn at %i Hz", async hz => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cell} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "quad-arm")!;
  const {id} = robot;
  controller.robots = [robot];
  // World 124. The dog is already facing the range with the carton when
  // the cook needs the neighbouring burner. Replay the complete escape path.
  const yaw = -.006;
  robot.pose = {t: [13.407049, 9.395074, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  controller.useWorldPhysics(new WorldFleet(bindings, worldRobotModels(), fixtures));
  try {
    const job = {id: "dry", worker: id, station: "pasta", phase: "deliver", progress: 0} as const;
    batch.assignments.set(id, job);
    batch.lots["dry-pasta"].holder = id;
    controller.setPayload(id, 1.1935104374, [.64, .09, 1.008]);
    cell["withdrawals"].set(id, {job: "dry", source: "pantry", stance: [...stations.pantry.approach],
      yaw: stations.pantry.yaw, steps: [], index: 0, cleared: true});
    controller.setTaskPath(id, [robot.pose.t], "Wait by the range");
    const packet = controller.step(1 / hz, idleCamera);
    const worker = cell["workers"](packet).find(w => w.id === id)!;
    cell["observeTraffic"](.2, packet);
    cell["direct"](worker, job);
    const traffic = cell["traffic"]!, track = traffic["tracks"].get(id)!;
    const route: [number, number][] = [[13.65, 9.65], [13.65, 13.15], [13.45, 13.35]];
    traffic["setPlan"](track, "make-way", route, "chef-line", "clear the next burner");
    cell["direct"](worker, job);
    expect(robot.active_path).toEqual(route.map(([x, y]) => [x, y, 0]));
    for (let i = 0; i < 3 * hz; i++) {
      const frame = controller.step(1 / hz, idleCamera).robots[0]!;
      expect(frame.payload!.mass_kg).toBeCloseTo(1.19351, 5);
      expect(frame.raw_subgoal_blender_m!.yaw).toBeCloseTo(stations.pasta.yaw, 6);
      expect(Math.abs(frame.pose_blender_m.yaw - stations.pasta.yaw)).toBeLessThan(.045);
    }
    expect(robot.active_path_idx).toBeGreaterThan(0);
    expect(robot.pose.t[1] - worker.position[1]).toBeGreaterThan(.20);
    // An ordinary approach still follows its first leg. The apron flag
    // alone must not make a loaded robot walk the whole route sideways.
    controller.setTaskPath(id, [[robot.pose.t[0], robot.pose.t[1] + .7, 0], [13.65, 13.15, 0], [13.45, 13.35, 0]],
      "Approach the range", {yaw: stations.pasta.yaw, toleranceM: .035, faceDockOnApproach: true});
    expect(controller.step(1 / hz, idleCamera).robots[0]!.raw_subgoal_blender_m!.yaw).toBeCloseTo(Math.PI / 2, 5);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 30_000);

// Seed 124's supported tray and the hand path recorded when it was set down.
function washedTrayAtSink(batch: KitchenMealService, cell: MealWorkcell, localProps: MealProps, id: string) {
  const {produce} = batch.lots;
  produce.at = "sink";
  localProps["deposited"].set("produce", {at: "sink", pose: {
    p: [2.09280502066, 18.91504265972, .92644413386],
    q: [-.0003297375051, .0004241338295, .70722936466, .70698397234],
  }});
  localProps.update(batch);
  cell["produceExit"] = {worker: id, pitch: -.22,
    cap: new Vector3(-.004248688275, .13736969183, -.09367988413),
    retreat: new Vector3(-.011483716459, .2032972514, -.09405172547),
    attitude: new Quaternion(-.15967237835, .15865125102, -.43117666621, .87373977514)};
  cell["producePinch"] = {worker: id, hand: 1,
    inTray: new Quaternion(-.10932971835, .13707773329, -.41290296432, .89373813266)};
}

for (const slip of [false, true]) test(slip
  ? "Optimus resumes a slipped wet approach at the same waypoint before crossing the sink rim"
  : "Optimus enters the 8 mm wet board dock before reaching for the washed tray", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  const id = "optimus-01", dt = 1 / 30, yaw = Math.PI / 2;
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  batch.assignments.set(id, {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"});
  const floorZones = parseFloorZones("shift"), sink = floorZones.find(zone => zone.id === "sink");
  if (!sink) throw new Error("Missing wet sink in shift floor");
  const world = new WorldFleet(bindings, worldRobotModels(), fixtures, {floorZones});
  controller.useWorldPhysics(world);
  controller.armPosture = worker => cadFleet.workArmAngles(worker);
  cell.start(batch.mode, batch.menu, batch);
  for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
  const robot = controller.robots[0]!;
  // Start with the hand down at the missed station from the three-tick
  // or zero-delay cold shift. Both local approaches use live readback.
  robot.pose = {t: slip ? [2.224065, 18.266325, 0] : [2.241005, 18.249083, 0],
    q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  washedTrayAtSink(batch, cell, localProps, id);
  // Register the robot in the world before the workcell dispatches the pickup.
  let packet = controller.step(dt, idleCamera), reached = false, docked = false;
  let previousStage = 0, missedWaypoint = false;
  const tray = localProps.cargo.get("produce");
  if (!tray) throw new Error("Missing fitted washed tray at the sink");
  const start = tray.getWorldPosition(new Vector3());
  const position = new Vector3();
  let loaded = 0;
  let clearOfSink = false, turned = false;
  try {
    // Allow two metres of loaded travel after the original pickup window.
    for (let tick = 0; tick < (slip ? 30 : 44 + 24) * 30; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const assignment = cell.snapshot()?.assignments.find(a => a.worker === id && a.id === "board");
      if (!assignment) throw new Error("The pickup must stay with Optimus throughout entry");
      const reading = world.read(id);
      if (!reading) throw new Error(`Missing board approach bumper at tick ${packet.tick}`);
      expect(reading.fallen).toBe(false);
      const hit = reading.bumper;
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        throw new Error(`Board pickup fixture strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
      }
      if (tick === 0) {
        expect(assignment.approachStage).toBe(0);
        expect(assignment.gripErrorM).toBeGreaterThan(.5);
      }
      if (!docked && controller.isTaskDocked(id)) {
        expect(robot.task?.toleranceM).toBe(.008);
        const [x, y] = robot.goal_pos_m;
        expect(Math.hypot(robot.pose.t[0] - x, robot.pose.t[1] - y)).toBeLessThanOrEqual(.008);
        docked = true;
      }
      const stage = assignment.approachStage ?? 0;
      if (stage > previousStage) expect(controller.isTaskDocked(id)).toBe(true);
      if (stage === 1 && !controller.isTaskDocked(id) && assignment.hand && assignment.via &&
          new Vector3(...assignment.hand).distanceTo(new Vector3(...assignment.via)) < .012) {
        missedWaypoint = true;
        expect(assignment.handReady).toBe(false);
        expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
      }
      previousStage = stage;
      if (stage >= 2 && (slip || !reached)) {
        expect(docked).toBe(true);
        expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
        expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
        expect(assignment.gripErrorM).toBeLessThan(.30);
        reached = true;
        if (slip && stage < 3) continue;
        if (slip) break;
      }
      if (batch.lots.produce.holder === id) {
        expect(assignment.phase).toBe("deliver");
        expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
        expect(packet.robots[0]?.payload?.mass_kg).toBeCloseTo(2.21738690367, 8);
        tray.getWorldPosition(position);
        // A lift alone can wedge the tray under the sprayer. Require
        // actual travel into the aisle with the load still on the bar.
        loaded++;
        // Keep the original pickup deadline, then follow the loaded
        // biped through the turn that drove it back into the sprayer.
        if (!clearOfSink && loaded >= 30 && position.distanceTo(start) > .35) {
          expect(tick).toBeLessThan(44 * 30);
          clearOfSink = true;
        }
        const angle = Math.abs(reading.yaw - yaw);
        if (!turned && angle > .20) {
          expect(reading.station[1]).toBeLessThan(sink.bounds[1]);
          turned = true;
        }
        if (turned && reading.station[0] > 4.25) break;
      }
    }
    expect(reached).toBe(true);
    if (slip) {
      expect(missedWaypoint).toBe(true);
      expect(previousStage).toBe(3);
    } else {
      expect(batch.lots.produce.holder).toBe(id);
      expect(loaded).toBeGreaterThanOrEqual(30);
      expect(position.distanceTo(start)).toBeGreaterThan(.35);
      expect(clearOfSink).toBe(true);
      expect(turned).toBe(true);
      expect(Math.abs(world.read(id)!.yaw - yaw)).toBeGreaterThan(1.25);
      expect(world.read(id)!.station[0]).toBeGreaterThan(4.25);
    }
    expect(batch.pickupHandoffs).toHaveLength(0);
    expect(batch.completed.has("board")).toBe(false);
    expect(controller.worldFall).toBeNull();
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 60_000);

test("Optimus carries the washed tray from the wet sink to board support under 2-tick delayed readback", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  const id = "optimus-01", dt = 1 / 30, yaw = Math.PI / 2;
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  batch.assignments.set(id, {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"});
  const floorZones = parseFloorZones("shift");
  const world = new WorldFleet(bindings, worldRobotModels(), fixtures, {floorZones});
  controller.useWorldPhysics(new DelayedWorldPhysics(world, 2));
  controller.armPosture = worker => cadFleet.workArmAngles(worker);
  cell.start(batch.mode, batch.menu, batch);
  for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
  const robot = controller.robots[0]!;
  robot.pose = {t: [2.241005, 18.249083, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  washedTrayAtSink(batch, cell, localProps, id);
  let packet = controller.step(dt, idleCamera);
  let heldTicks = 0, clearedDrainboard = false, minPivotYaw = Infinity, ahead = -Infinity, bent = 0;
  try {
    for (let tick = 0; tick < 180 * 30; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const reading = world.read(id);
      if (!reading) throw new Error(`Missing delayed board delivery reading at tick ${packet.tick}`);
      expect(reading.fallen).toBe(false);
      const hit = reading.bumper;
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        throw new Error(`Delayed board delivery fixture strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
      }
      if (robot.mission_leg === "Face the board aisle") minPivotYaw = Math.min(minPivotYaw, reading.yaw);
      // From the turn at the sink to the board, how far its balance gets ahead of the middle of its feet as it stands.
      const {feet: [left, right], dcm} = reading.controller, leg = robot.mission_leg;
      if (batch.lots.produce.holder === id && batch.assignments.get(id)?.phase === "deliver" && reading.controller.standing &&
          !(controller.isTaskDocked(id) && cell["withdrawals"].get(id)?.cleared) &&
          (leg === "Face the board aisle" || leg === "Clear the drainboard" || cell["withdrawals"].get(id)?.cleared)) {
        ahead = Math.max(ahead, (dcm[0] - (left!.at[0] + right!.at[0]) / 2) * Math.cos(reading.yaw) +
          (dcm[1] - (left!.at[1] + right!.at[1]) / 2) * Math.sin(reading.yaw));
        bent = Math.min(bent, reading.angles["waist.pitch"]!);
      }
      const withdraw = cell["withdrawals"].get(id);
      if (withdraw?.cleared) {
        expect(withdraw.sinkLowered).toBe(false);
        clearedDrainboard = true;
      }
      if (batch.lots.produce.holder === id) {
        expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
        heldTicks++;
      }
      if (batch.completed.has("board")) break;
    }
    console.log(`washed tray, sink to board: balance at most ${(ahead * 1e3).toFixed(0)} mm ahead of its feet's middle, waist bent ${(-bent).toFixed(2)} rad`);
    // Its soles end 95 mm ahead of their middle; bent over the tray, it stood with its balance beyond them.
    expect(ahead).toBeLessThan(.07);
    expect(bent).toBeGreaterThan(-.1);
    expect(clearedDrainboard).toBe(true);
    expect(minPivotYaw).toBeGreaterThan(-0.25);
    expect(heldTicks).toBeGreaterThan(2000);
    expect(batch.completed.has("board")).toBe(true);
    expect(batch.lots.produce).toMatchObject({at: "board", holder: null});
    expect(contacts.supportsResting("produce", stations.board.fixture)).toBe(true);
    expect(controller.worldFall).toBeNull();
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 240_000);

for (const drift of [false, true]) test.each([30, 32])(
  `Optimus re-enters above the sink rim after returning to gait at %i Hz${drift ? " while recentering" : ""}`, async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, dt = 1 / hz;
  controller.robots = [robot];
  // Seed 124 at 290.9667 s. The stance has recovered but the aisle-side
  // hand has returned to gait since the last approach to the bar.
  robot.pose.t = [2.232589196416, 18.25415359829, 0];
  robot.yaw_rad = 1.567226167827;
  robot.pitch_rad = .003016807565;
  robot.roll_rad = .000052264058;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.00382680441, -.00533431769, .87882628267];
  robot.joints.world_settled = true;
  robot.joints.leg_angles_rad = {"waist.pitch": -.052449528875, "waist.yaw": .006044181701};
  const job = {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"} as const;
  batch.assignments.set(id, job);
  washedTrayAtSink(batch, cell, localProps, id);
  let frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 0})).toBe(true);
  const worker = cell["workers"](frame).find(w => w.id === id)!;
  cell["direct"](worker, job);
  robot.task!.holding = true;
  frame = controller.snapshot();
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  const stage = {key: "board/collect/sink/", step: 7, closing: true};
  cell["handStages"].set(id, stage);
  const hand = new Vector3(), target = cell["target"](job)!;
  try {
    expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
    expect(hand.distanceTo(target)).toBeGreaterThan(.6);
    expect(controller.isTaskDocked(id)).toBe(true);
    // A stale collect packet is never a reason to open an owned tray.
    batch.lots.produce.holder = id;
    cell["direct"](worker, job);
    expect(stage).toMatchObject({step: 7, closing: true});
    batch.lots.produce.holder = null;
    expect(controller.isTaskDocked(id)).toBe(true);
    let above = false, reached = false, capS = 0;
    for (let tick = 0; tick < 8 * hz; tick++) {
      cell.beforeStep(dt, frame);
      if (!tick) {
        expect(stage.step).toBe(0);
        expect(stage.closing).toBeFalsy();
      }
      const atCap = stage.step === 3;
      const lean = cadFleet.saveWorkGrip(id)?.waistPitch;
      // Replay the rise from walking height over the next 1.2 s.
      const rise = Math.min(1, tick * dt / 1.2);
      // During a lateral correction the knee height changes again. The
      // hand must stay above the bar even after the feet are centred.
      if (drift && atCap && !capS) robot.pose.t[0] = robot.goal_pos_m[0] + .0074;
      if (atCap) capS += dt;
      const knee = drift && atCap ? .015 * Math.max(0, 1 - Math.abs(capS - .4) / .4) : 0;
      robot.joints.world_root = [.00382680441 * (1 - rise), -.00533431769 * (1 - rise),
        .87882628267 + (.9673 - .87882628267) * rise + knee];
      frame = controller.step(dt, idleCamera);
      cell.afterStep(frame);
      if (atCap) {
        const pitch = cadFleet.saveWorkGrip(id)!.waistPitch!;
        expect(Math.abs(pitch - lean!)).toBeLessThanOrEqual(.15 * dt + 1e-10);
        if (drift && capS < .8 + .45 - dt) expect(stage.step).toBe(3);
      }
      expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
      expect(batch.pickupHandoffs).toHaveLength(0);
      expect(contacts.last!.agents.get(id)!.contacts.some(c =>
        c.a.link === "left.hand.index.pip" && c.b.fixture === "fx_veg_sink_prep_1")).toBe(false);
      if (hand.y > target.y + .045 && -hand.z < -target.z - .075) above = true;
      if (hand.distanceTo(target) < .012) {
        expect(stage.step).toBe(7);
        reached = true;
        break;
      }
      expect(batch.lots.produce.holder).toBeNull();
    }
    const stop = JSON.stringify({stage, hand, via: cell["intermediate"].get(id),
      docked: controller.isTaskDocked(id), contact: contacts.last?.agents.get(id)?.contacts[0]});
    expect(above, stop).toBe(true);
    expect(capS).toBeGreaterThan(0);
    if (drift) expect(capS).toBeGreaterThanOrEqual(.8 + .45 - dt);
    else expect(cell["handStages"].get(id)?.settleAtCap).toBeUndefined();
    expect(reached, stop).toBe(true);
    cell.beforeStep(dt, frame);
    expect(stage.step).toBe(7);
    expect(cell["intermediate"].has(id)).toBe(false);
    let interrupted = false;
    for (let tick = 0; tick < 4 * hz && !batch.lots.produce.holder; tick++) {
      frame = controller.step(dt, idleCamera);
      // Replay a lost support sample between the accepted pinch and
      // the next pickup dwell. Both pads are already bearing on steel.
      const lost = drift && !interrupted && cadFleet.workContactReached(id, target) &&
        contacts.grasp.opposedPinch(id, "produce", cadFleet);
      if (lost) {
        robot.joints.world_settled = false;
        frame = controller.snapshot();
      }
      cell.afterStep(frame);
      if (lost) {
        expect(controller.isTaskDocked(id)).toBe(false);
        expect(cell["ready"].get(id)).toBe(false);
        expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
        expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
      }
      cell.beforeStep(dt, frame);
      if (lost) {
        expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
        interrupted = true;
        robot.joints.world_settled = true;
      }
      expect(stage.step).toBe(7);
      expect(batch.pickupHandoffs).toHaveLength(0);
    }
    expect(interrupted).toBe(drift);
    expect(batch.lots.produce).toMatchObject({holder: id});
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 30_000);

test.each([30, 32])("Optimus unloads the rigid thumb shell before taking the washed tray at %i Hz",
  hz => recoverWashedTray(hz, "thumb"), 30_000);
test.each([30, 32])("Optimus seats the washed tray at full elbow extension at %i Hz",
  hz => recoverWashedTray(hz, "elbow"), 30_000);

async function recoverWashedTray(hz: number, limit: "thumb" | "elbow") {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, dt = 1 / hz;
  controller.robots = [robot];
  // Service-clock second reach at t280, before the knee drop. For the full-extension case
  // fit the camera run's wrist position relative to this same supported bar.
  robot.pose.t = [2.236555352737, 18.25336698297, 0];
  robot.yaw_rad = 1.570779159308;
  robot.pitch_rad = .00018521624;
  robot.roll_rad = -.00002199595;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.00011144516, -.00000503514, .972855474];
  if (limit === "elbow") {
    robot.pose.t = [2.233, 18.24826, 0];
    robot.yaw_rad = Math.PI / 2;
    robot.joints.world_root = [.001222, .00042, .967167];
  }
  robot.joints.world_settled = true;
  robot.joints.leg_angles_rad = {"waist.pitch": -.220005339775, "waist.yaw": .00000016763};
  const job = {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"} as const;
  batch.assignments.set(id, job);
  batch.lots.produce.at = "sink";
  localProps["deposited"].set("produce", {at: "sink", pose: {
    p: [2.092893261314, 18.91526556067, .926470219765],
    q: [-.00034192413, .000473348068, .70726547952, .706947806071],
  }});
  localProps.update(batch);
  cell["produceExit"] = {worker: id, pitch: -.22,
    cap: new Vector3(-.0037154739, .13636826676, -.09542937852),
    retreat: new Vector3(-.00662762536, .20489502295, -.09629894547),
    attitude: new Quaternion(-.13941438918, .15755753791, -.43211009709, .87693791931)};
  cell["producePinch"] = {worker: id, hand: 1,
    inTray: new Quaternion(-.09480449837, .132243042, -.4097850984, .89755225923)};
  let frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.210277119833, -.100509880448, -.14663898812, .124974789514, .448900556358, -.323414830814, .413838263779,
    -.77315673828125, -.8891302490234375, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.6132275390625, -.54271850586, -.65126220703];
  // First reach at 310.875 s in the camera run. Replay the measured arm against the fitted sink fixture.
  if (limit === "elbow") left.splice(0, 7, 1.271576667302, -.110654949961, -.196024188933, .03,
    .493397017757, -.29533347901, .403481107166);
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left],
    waistPitch: -.22, waistYaw: 0, carryAttitude: [-.07828200545, .1398985487, -.40820895295, .89870227241]})).toBe(true);
  cell["handStages"].set(id, {key: "board/collect/sink/", step: 7, closing: true, sinkRetry: limit === "thumb"});
  cell["direct"](cell["workers"](frame).find(w => w.id === id)!, job);
  robot.task!.holding = true;
  frame = controller.snapshot();
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  try {
    const pads = contacts.grasp.pinchWitnesses(id, "produce", cadFleet, .002);
    if (!pads) throw new Error("The recorded lining pair must straddle the washed tray handle");
    if (limit === "elbow") {
      expect(cadFleet.workJointMargins(id)).toMatchObject({limitingJoint: "left.elbow", minMarginRad: 0});
      expect(pads.index.gap_m).toBeLessThan(-.0004);
      expect(pads.thumb.gap_m).toBeGreaterThan(.0004);
      const compression = -(pads.index.gap_m + pads.thumb.gap_m);
      expect(compression).toBeGreaterThan(0);
      expect(compression).toBeLessThan(contacts.grasp.give / 8);
    } else {
      expect(pads.index.gap_m).toBeGreaterThan(.0001);
      expect(pads.thumb.gap_m).toBeLessThan(-.0004);
    }
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(false);
    expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
    for (let tick = 0; tick < 6 * hz && !batch.lots.produce.holder; tick++) {
      cell.beforeStep(dt, frame);
      const drop = Math.min(1, (tick + 1) * dt / .25);
      if (limit === "thumb") robot.joints.world_root = [.00011144516 * (1 - drop), -.00000503514, .972855474 - .005513765 * drop];
      const next = controller.snapshot();
      cell["accept"](frame, next);
      frame = next;
      cell.afterStep(frame);
      expect(batch.pickupHandoffs).toHaveLength(0);
      if (batch.lots.produce.holder) expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    }
    expect(batch.lots.produce.holder, JSON.stringify(contacts.grasp.pinchWitnesses(id, "produce", cadFleet, .002))).toBe(id);
  } finally {
    cell.dispose();
  }
}

for (const rigid of [true, false]) test.each([30, 32])(
  `an in-dock ${rigid ? "thumb stop" : "accepted reach"} yields the washed tray only while the pinch is missing at %i Hz`, async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  try {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    cell.start(batch.mode, batch.menu, batch);
    for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
    controller.robots = [robot];
    // Camera replay at 152.75 s (9tfni). The wrist has reached the bar.
    // The normal reach seats both pads two frames later.
    const {id} = robot, yaw = 1.570769605542175, dt = 1 / hz;
    robot.pose = {t: [2.240960250378, 18.25254958647, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
    robot.yaw_rad = yaw;
    const goal: [number, number] = [2.233218404154, 18.254539443235];
    controller.setTaskPath(id, [[...goal, 0]], "Collect washed tray", {yaw: Math.PI / 2, toleranceM: .008});
    const dock = robot.task;
    if (!dock) throw new Error("Missing washed-tray pickup dock");
    dock.holding = true;
    expect(controller.isTaskDocked(id)).toBe(true);
    const tray = new Matrix4().fromArray([
      -.000672324068, -.00093872277, -.99999933339, 0, .000317804243, .999999508699, -.000938936602, 0,
      .99999972349, -.000318435301, -.000672025407, 0, 2.093176453993, .926574698523, -18.906614298464, 1,
    ]);
    const job = {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"} as const;
    batch.assignments.set(id, job);
    const lot = batch.lots.produce, kg = lot.kg;
    lot.at = "sink";
    const packet = controller.snapshot();
    cadFleet.sync(packet.robots, id, null, false);
    const grip = cadFleet.saveWorkGrip(id)!;
    const left = [1.095316226503, -.110936147091, .076019681427, .396074072607, .222376406169,
      -.498126954568, .435378559779, -.762363549819, -.876718082292, -.9, -1.035, -.9, -1.035,
      -.9, -1.035, -.6132275390625, -.542718505859, -.651262207031];
    cell["docks"].set(id, goal);
    const stage = {key: "board/collect/sink/", step: 7, closing: true};
    cell["handStages"].set(id, stage);
    const restore = (angles: number[], lift = 0) => {
      const pose = kitchenLocalPoseFromThreeMatrix(tray.clone().premultiply(new Matrix4().makeTranslation(0, lift, 0)));
      localProps["deposited"].set("produce", {at: "sink", pose});
      localProps.update(batch);
      expect(cadFleet.restoreWorkGrip(id, {...grip, hand: 1, activeMask: 2, waistPitch: -.22,
        angles: [grip.angles[0]!, angles]})).toBe(true);
      const target = cell["target"](job)!;
      cell["claimedTarget"].set(id, target);
      contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
      cell["ready"].set(id, cadFleet.workContactReached(id, target));
    };
    restore(left);
    const crew = cell["workers"](packet), worker = crew.find(w => w.id === id)!;
    expect(cell["ready"].get(id)).toBe(true);
    expect(worker.handReady?.(job)).toBe(false);
    expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);

    const world = contacts.world, link = "left.hand.thumb.ip";
    if (rigid) {
      // Press the fitted distal shell toward the original steel until a
      // repeated inward proposal admits no travel. Keep the other links still.
      const gap = world.gapsBetween({agent: id, link, shape: 1}, {agent: "produce", shape: 20}, .025)[0]!;
      expect(gap.gap_m).toBeCloseTo(.00166705, 6);
      const first = world.committedPose(id)?.links[link];
      if (!first) throw new Error("Missing fitted thumb");
      const to: RigidPose = {p: new Vector3(...first.p).addScaledVector(new Vector3(...gap.normal), -.003).toArray(), q: first.q};
      for (let i = 0; i < 16; i++) {
        const {root, links} = world.committedPose(id)!;
        const motions: AgentProposal["links"] = {};
        for (const [name, from] of Object.entries(links)) motions[name] = {from, to: name === link ? to : from};
        contacts.last = world.resolve([{id, root: {from: root, to: root}, links: motions}]);
        if (contacts.last.agents.get(id)?.fraction === 0) break;
      }
    }
    const stop = contacts.last;
    if (!stop) throw new Error("Missing fitted sink contact resolution");
    const stopped = stop.agents.get(id);
    if (rigid) {
      expect(stopped?.fraction).toBe(0);
      expect(stopped?.contacts.some(c => !c.compliant && c.a.link === link && c.b.fixture === "vessel:produce")).toBe(true);
    } else {
      // Full acceptance of a stationary wrist need not mean both pads bear load.
      expect(stopped?.fraction).toBe(1);
      expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(false);
      const pads = contacts.grasp.pinchWitnesses(id, "produce", cadFleet, contacts.grasp.give);
      if (!pads) throw new Error("Expected both pads within reach of the same bar");
      expect(pads.thumb.gap_m).toBeGreaterThan(.0006);
      expect(pads.index.gap_m).toBeLessThan(-.0016);
    }
    const observe = (ticks: number) => {
      contacts.last = stop;
      for (let i = 0; i < ticks; i++) cell["clearBlockedPickups"](batch, crew, packet, dt);
    };
    if (!rigid) {
      // Replay the same fitted stance with and without a settled world reading.
      const reading = packet.robots[0]!;
      const root = cadFleet.visuals.get(id)?.posed.find(p => p.link.parent < 0)?.node.position;
      if (!root) throw new Error("Missing fitted Optimus base");
      reading.joints.world_root = [0, 0, root.y];
      reading.joints.world_settled = false;
      observe(9 * hz);
      expect(batch.pickupHandoffs).toHaveLength(0);
      reading.joints.world_settled = true;
      stage.closing = false;
      observe(9 * hz);
      expect(batch.pickupHandoffs).toHaveLength(0);
      stage.closing = true;
      // A brief obstruction while the base is still travelling cannot
      // contribute to the eight seconds at rest.
      observe(2 * hz);
      reading.velocity.speed_mps = .04;
      observe(1);
      expect(cell["blockedPickups"].has(id)).toBe(false);
      reading.velocity.speed_mps = 0;
    }
    observe(7 * hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    if (!rigid) expect(cell["blockedPickups"].get(id)?.seconds).toBeCloseTo(7);
    restore([1.095920559584, -.110679367479, .076136590661, .391388545194,
      .221798330409, -.493659077767, .434065452697, ...left.slice(7)]);
    expect(worker.handReady?.(job)).toBe(true);
    observe(9 * hz);
    expect(cell["blockedPickups"].has(id)).toBe(false);
    expect(batch.pickupHandoffs).toHaveLength(0);
    restore(left, .015);
    expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(false);
    observe(9 * hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    restore(left);
    expect(cell["ready"].get(id)).toBe(true);
    expect(worker.handReady?.(job)).toBe(false);
    dock.holding = false;
    observe(9 * hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    dock.holding = true;
    lot.holder = id;
    observe(9 * hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    lot.holder = null;
    observe(8 * hz - 1);
    expect(batch.pickupHandoffs).toHaveLength(0);
    for (const member of crew) if (member !== worker) member.available = false;
    observe(hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    const cook = crew.find(w => w.id === "chef-prep")!;
    cook.available = true;
    observe(1);
    const fixture = rigid ? "vessel:produce" : expect.stringMatching(/^kinematic:veg-sink-prep-1(:|$)/);
    expect(batch.pickupHandoffs).toEqual([expect.objectContaining({worker: id, job: "board", fixture})]);
    expect(cell["releasing"].get(id)).toMatchObject({unheld: true, clearOfStation: false, blockedOnVessel: rigid, unopposedPad: true});
    expect(lot).toMatchObject({at: "sink", holder: null, kg});
    batch.advance(dt, crew, "measured", ["sink"]);
    expect(batch.assignments.has(cook.id)).toBe(false);
    let frame = packet;
    for (let tick = 0; tick < 15 * hz && ![...batch.assignments.values()].some(a => a.id === "board"); tick++) {
      cell.beforeStep(dt, frame);
      frame = controller.step(dt, idleCamera);
      cell.afterStep(frame);
      expect(lot).toMatchObject({at: "sink", holder: null, kg});
      expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
    }
    const release = cell["releasing"].get(id);
    expect(!release || release.clearOfStation, JSON.stringify({release, at: robot.pose.t,
      contact: contacts.last?.agents.get(id)?.contacts[0], jobs: [...batch.assignments.values()]})).toBe(true);
    expect(world.gapsBetween({agent: id}, {agent: "produce"}, .01)).toHaveLength(0);
    expect(batch.assignments.get(cook.id)).toMatchObject({id: "board", phase: "collect", progress: 0});
    expect(batch.completed.has("board")).toBe(false);
    let heldTicks = 0;
    for (let tick = 0; tick < 55 * hz && !batch.completed.has("board"); tick++) {
      cell.beforeStep(dt, frame);
      frame = controller.step(dt, idleCamera);
      cell.afterStep(frame);
      const holder = batch.lots.produce.holder;
      if (holder) {
        expect(holder).toBe(cook.id);
        expect(lot.kg).toBe(kg);
        expect(contacts.grasp.opposedPinch(cook.id, "produce", cadFleet)).toBe(true);
        heldTicks++;
      }
    }
    expect(batch.completed.has("board"), JSON.stringify(cell.snapshot()?.assignments)).toBe(true);
    expect(heldTicks).toBeGreaterThan(hz);
    expect(lot).toMatchObject({at: "board", holder: null, kg});
    expect(contacts.supportsResting("produce", stations.board.fixture)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 80_000);

for (const retry of [false, true]) test.each([30, 32])(
  `a stalled sink stance yields only the supported unheld pickup at %i Hz${retry ? " on re-entry" : ""}`, async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
  batch.lots.produce.at = "sink";
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  controller.robots = [robot];
  // World shift 102. The empty arm has returned to rest at stage three.
  const {id} = robot, yaw = 1.57078797018, goal: [number, number] = [2.235094454, 18.254539443];
  robot.pose.t = [2.227667614, 18.248012603, 0];
  robot.yaw_rad = yaw;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [0, 0, .96782];
  robot.joints.world_settled = true;
  controller.setTaskPath(id, [[...goal, 0]], "Collect washed tray", {yaw, toleranceM: .008});
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const job = {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"} as const;
  batch.assignments.set(id, job);
  // Restore the supported drainboard pose from the seed 111 release replay.
  const tray = new Matrix4().fromArray([
    -.000684059385, -.000391630412, -.999999689344, 0, .000386625641, .999999848469, -.00039189495, 0,
    .999999691292, -.000386893601, -.000683907867, 0, 2.092530189, .92678003589, -18.904013718769, 1,
  ]);
  const place = (matrix: Matrix4) => {
    localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(matrix)});
    localProps.update(batch);
    contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), 1 / hz, []);
    expect(contacts.last!.agents.get(id)!.fraction).toBe(1);
    cell["claimedTarget"].set(id, cell["target"](job));
  };
  const crew = cell["workers"](packet);
  const cook = crew.find(w => w.id === "chef-prep")!;
  const stage = {key: "board/collect/sink/", step: retry ? 0 : 3, sinkRetry: retry};
  cell["handStages"].set(id, stage);
  cell["docks"].set(id, goal);
  const observe = (ticks: number) => {
    for (let i = 0; i < ticks; i++) cell["clearBlockedPickups"](batch, crew, packet, 1 / hz);
  };
  // The inventory alone cannot establish that the drainboard bears the load.
  place(tray.clone().premultiply(new Matrix4().makeTranslation(0, .015, 0)));
  expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(false);
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  place(tray);
  expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
  const reading = packet.robots[0]!;
  reading.joints.world_settled = false;
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  reading.joints.world_settled = true;
  reading.velocity.speed_mps = .04;
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  reading.velocity.speed_mps = 0;
  observe(7 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  // Coming back inside tolerance resets the observation.
  const pose = reading.pose_blender_m, x = pose.x, y = pose.y;
  pose.x = goal[0];
  pose.y = goal[1];
  observe(9 * hz);
  pose.x = x;
  pose.y = y;
  observe(2 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  // Waiting in the aisle is not a missed dock, even at the last waypoint.
  pose.x = goal[0] + .035;
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  pose.x = x;
  // Step zero on a first arrival has never reached the tray. A hand
  // starting over after a failed final approach has.
  stage.step = 0;
  stage.sinkRetry = false;
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  if (retry) {
    // On the D3 return the wrist can stop just short of the first
    // hover. Only time spent stalled on a retry at the dock counts.
    const station: [number, number] = [x, y];
    controller.setTaskPath(id, [[...station, 0]], "Retry washed tray", {yaw, toleranceM: .008});
    if (!robot.task) throw new Error("Missing retry dock");
    robot.task.holding = true;
    cell["docks"].set(id, station);
    reading.goal_pos_m = [...station, 0];
    expect(controller.isTaskDocked(id)).toBe(true);
    const hand = new Vector3();
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
    const hover = hand.clone();
    hover.y += .030;
    stage.step = 1;
    cell["intermediate"].set(id, hover);
    observe(9 * hz);
    expect(batch.pickupHandoffs).toHaveLength(0);
    stage.sinkRetry = true;
    // A short oscillation at the cuff returns to the previous best
    // distance. It cannot count as progress on every return stroke.
    const fitted = cadFleet.saveWorkGrip(id);
    if (fitted?.waistPitch === undefined) throw new Error("Missing fitted waist at the sink");
    const shifted = {...fitted, waistPitch: fitted.waistPitch - .045};
    const away = new Vector3();
    expect(cadFleet.restoreWorkGrip(id, fitted, 1, shifted)).toBe(true);
    expect(cadFleet.readToolFrame(id, away, new Quaternion())).toBe(true);
    expect(away.distanceTo(hand)).toBeGreaterThan(.010);
    hover.copy(hand).addScaledVector(hand.clone().sub(away).normalize(), .030);
    expect(cadFleet.restoreWorkGrip(id, fitted)).toBe(true);
    observe(3 * hz);
    expect(cadFleet.restoreWorkGrip(id, fitted, 1, shifted)).toBe(true);
    observe(1);
    expect(cadFleet.restoreWorkGrip(id, fitted)).toBe(true);
    observe(4 * hz - 1);
    expect(cell["blockedPickups"].get(id)?.seconds).toBeCloseTo(7);
    hover.lerp(hand, .2);
    observe(1);
    expect(cell["blockedPickups"].get(id)?.seconds).toBeCloseTo(1 / hz);
    hover.copy(hand);
    observe(1);
    expect(cell["blockedPickups"].has(id)).toBe(false);
    expect(batch.pickupHandoffs).toHaveLength(0);
    cell["intermediate"].delete(id);
    controller.setTaskPath(id, [[...goal, 0]], "Collect washed tray", {yaw, toleranceM: .008});
    cell["docks"].set(id, goal);
    reading.goal_pos_m = [...goal, 0];
  }
  stage.step = retry ? 0 : 3;
  stage.sinkRetry = retry;
  batch.lots.produce.holder = id;
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  batch.lots.produce.holder = null;
  for (const w of crew) if (w.id !== id) w.available = false;
  // A free G1 cannot take this handle with its support palm.
  crew.push({id: "g1-01", role: "humanoid", tool: "palm-support", position: goal, available: true});
  observe(9 * hz);
  expect(batch.pickupHandoffs).toHaveLength(0);
  cook.available = true;
  observe(1);
  expect(batch.pickupHandoffs).toEqual([expect.objectContaining({
    job: "board", worker: id, fixture: "stance:" + stations.sink.fixture,
  })]);
  expect(batch.completed.has("board")).toBe(false);
  expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
  expect(cell["releasing"].get(id)).toMatchObject({unheld: true, clearOfStation: false});
  expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
  batch.advance(1 / hz, crew, "measured", ["sink"]);
  expect(batch.assignments.has(cook.id)).toBe(false);
  batch.advance(1 / hz, crew, "measured");
  expect(batch.assignments.get(cook.id)).toMatchObject({id: "board", phase: "collect", progress: 0});
  cell.dispose();
});

test.each([30, 32])("after a refused stride Optimus steps back to its accepted stance and frees its hand from the washed tray at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
  batch.lots.produce.at = "sink";
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  controller.robots = [robot];
  const {id} = robot, dt = 1 / hz, yaw = 1.570795952;
  // Supply shift with six ticks of readback delay, 282.6 s. The hand met the tray in the middle of a stride. The feet
  // settled 37 mm past the last pose that the contact sweep had accepted, and the pelvis rose from the stride. The
  // accepted pelvis still leaned by 2 mrad: without that lean the fingers miss the rim on the way.
  const accepted: Vec3 = [2.218090541, 18.22807925, .900288652], settled: Vec3 = [2.237487298, 18.259447539, .967165028];
  const goal: [number, number] = [2.233079111, 18.254539443], acceptedPitch = -.002040646;
  const stand = ([x, y, z]: Vec3, pitch = 0) => {
    const s = Math.sin(yaw / 2), c = Math.cos(yaw / 2), t = Math.sin(pitch / 2), u = Math.cos(pitch / 2);
    robot.pose = {t: [x, y, 0], q: [-s * t, c * t, s * u, c * u]};
    robot.pitch_rad = pitch;
    robot.yaw_rad = yaw;
    robot.joints.physics = "frankensim-world";
    robot.joints.world_root = [0, 0, z];
    robot.joints.world_settled = true;
  };
  const hand = (): AgentResolution => contacts.last!.agents.get(id)!;
  const tray = new Matrix4().fromArray([
    -.000581012055, -.001256130211, -.99999904228, 0, .000218332098, .999999187074, -.001256257246, 0,
    .999999807378, -.00021906179, -.000580737329, 0, 2.093050291236, .926451020969, -18.915431982335, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(tray)});
  localProps.update(batch);
  stand(accepted, acceptedPitch);
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  cadFleet.setWorkTarget(id, new Vector3(2.009, 1.09, -18.938), .036, dt);
  const fitted = cadFleet.saveWorkGrip(id);
  if (!fitted) throw new Error("Missing fitted Optimus grip at the sink");
  expect(cadFleet.restoreWorkGrip(id, {...fitted, hand: 1, activeMask: 2, freeClearMask: 0, waistPitch: -.22, waistYaw: 0, angles: [
    [.049136573, -.089421086, .040047193, .211624753, .00001139, .050772752, .049926475, .205439763, .236993623,
      .256638636, .296186322, .256745059, .296231795, .257064815, .296368359, .477557842, .219248159, .262728557],
    [1.082583849, .024063099, -.007672675, .420762832, .510812862, -.080129257, .18295469, -.612316895, -.704164429,
      -.9, -1.035, -.9, -1.035, -.9, -1.035, -.539360352, -.432513427, -.519016113],
  ]})).toBe(true);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  expect(hand().fraction).toBe(1);

  stand(settled);
  batch.assignments.set(id, {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"});
  controller.setTaskPath(id, [[...goal, 0]], "Collect washed tray", {yaw, toleranceM: .008});
  robot.task!.holding = true;
  cell["docks"].set(id, goal);
  cell["handStages"].set(id, {key: "board/collect/sink/", step: 4});
  cell["claimedTarget"].set(id, new Vector3(2.093079111, 1.058450914, -18.915597808));
  packet = controller.snapshot();
  const crew = cell["workers"](packet), wrist = new Vector3(), stopped = new Vector3();
  cell["accept"](packet, packet);
  expect(hand().fraction).toBeLessThan(.02);
  for (let tick = 0; tick < 9 * hz && !batch.pickupHandoffs.length; tick++) {
    cell["clearBlockedPickups"](batch, crew, packet, dt);
  }
  expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job: "board", worker: id, fixture: "vessel:produce"})]);
  expect(cadFleet.readToolFrame(id, stopped, new Quaternion())).toBe(true);
  expect(Math.hypot(robot.goal_pos_m[0] - accepted[0], robot.goal_pos_m[1] - accepted[1])).toBeLessThan(.001);

  // The feet walk to the commanded stance at the slowest unwinding speed while the hand withdraws.
  let freed = false;
  for (let tick = 0; tick < 3 * hz && !freed; tick++) {
    const before = controller.snapshot(), [x, y] = robot.pose.t;
    const dx = robot.goal_pos_m[0] - x, dy = robot.goal_pos_m[1] - y;
    const step = Math.min(1, .08 * dt / Math.max(1e-9, Math.hypot(dx, dy)));
    stand([x + step * dx, y + step * dy, settled[2]]);
    cell["accept"](before, controller.snapshot());
    freed = !contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .048).length;
  }
  expect(freed).toBe(true);
  expect(cadFleet.readToolFrame(id, wrist, new Quaternion())).toBe(true);
  expect(wrist.distanceTo(stopped)).toBeGreaterThan(.03);
  expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
  expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
  cell.dispose();
}, 60_000);

test("the free shoulder clears the measured index and hip without overwriting a working joint (2ufwz)", async () => {
  const map = manifestFromKitchenFiles(await asset("assets/commissary_catering_3200.site_metadata.json").json(), scene);
  const fleet = new CommissaryFleetController(map, "service"), cad = new KitchenCadFleet();
  fleet.startServiceShift("hybrid");
  const r = fleet.snapshot().robots.find(body => body.id === "optimus-01")!;
  // Raw world encoder sample from tick 5388. Whole-body translation/attitude
  // cancel in this self-distance. This checks the target, not motor response.
  const angles = {
    "waist.yaw": .0020894856, "waist.pitch": -.0732937329,
    "right.shoulder.pitch": .0743266527, "right.shoulder.roll": .0630968243, "right.shoulder.yaw": .0363287013,
    "right.elbow": .2314684984, "right.forearm.roll": .2222258229,
    "right.wrist.pitch": -.161145036, "right.wrist.yaw": -.1238998902,
    "right.hand.index.mcp": .1981501499, "right.hand.index.pip": .2339832408,
    "right.hip.yaw": -.0894905058, "right.hip.roll": -.0227034761, "right.hip.pitch": .5791337652,
  };
  const gap = (roll: number) => {
    r.joints = {...r.joints, physics: "frankensim-world", world_root: [0, 0, .88465],
      leg_angles_rad: {...angles, "right.shoulder.roll": roll}};
    cad.sync([r], r.id, null, false);
    cad.group.updateMatrixWorld(true);
    const links = cad.visuals.get(r.id)!.posed;
    const finger = links.find(p => p.link.name === "right.hand.index.pip")!;
    const thigh = links.find(p => p.link.name === "right.hip.pitch")!;
    return solidGap(bodyLinkShapes(finger.link)[2]!, poseFromThreeMatrix(finger.node.matrixWorld),
      bodyLinkShapes(thigh.link)[1]!, poseFromThreeMatrix(thigh.node.matrixWorld)).gap;
  };
  expect(gap(angles["right.shoulder.roll"])).toBeCloseTo(-.008349523, 6);
  const work = {"left.shoulder.roll": -.0726, "left.elbow": .5956, "waist.pitch": angles["waist.pitch"]};
  const command = optimusDockPosture(work, 2.1655)!;
  expect(command).toMatchObject(work);
  expect(gap(command["right.shoulder.roll"]!)).toBeGreaterThan(0);
  const rest = worldRobotModels().optimus!.restAngles!;
  expect(command["right.shoulder.roll"]).toBe(rest["right.shoulder.roll"]);
  expect(optimusDockPosture({"right.shoulder.roll": .07}, 2)!["left.shoulder.roll"]).toBe(rest["left.shoulder.roll"]);
  for (const other of [null, {"waist.pitch": .03}, {...work, "right.elbow": .1}, {...work, "right.shoulder.roll": .02}]) {
    expect(optimusDockPosture(other, 2)).toBe(other);
    expect(optimusDockPosture(other, 2, true)).toBe(other);
    expect(optimusDockPosture(other, 0, "reach")).toBe(other);
  }
  expect(optimusDockPosture(work, 0)).toBe(work);
  expect(optimusDockPosture(work, 0, true)).toBe(work);
  expect(optimusDockPosture(work, 0, "reach")).toEqual({
    ...work, "right.shoulder.roll": rest["right.shoulder.roll"]!, "right.shoulder.pitch": -.24,
  });
  expect(command["right.shoulder.pitch"]).toBeUndefined();
});

test("Optimus seats both pads on the cooler bar with one tick of world readback delay", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  controller.useWorldPhysics(new DelayedWorldPhysics(new WorldFleet(bindings, worldRobotModels(), fixtures), 1));
  controller.armPosture = id => cadFleet.workArmAngles(id);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const id = "optimus-01", tray = localProps.cargo.get("produce")!, hz = 32, dt = 1 / hz;
  const start = tray.getWorldPosition(new Vector3()), at = new Vector3();
  let packet = controller.snapshot(), held = 0;
  let closest = Infinity;
  // From storage, the delayed approach can leave only 10 µm of combined
  // compression. Overdriving the loose pad swaps the air gap every tick.
  for (let tick = 0; tick < 38 * hz; tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleCamera);
    cell.afterStep(packet);
    if (contacts.last?.agents.get(id)?.carried.produce) {
      expect(batch.lots.produce).toMatchObject({holder: id});
      expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
      // The free index entered the thigh on the first loaded step (2ufwz).
      // Measure the committed poses even on ticks where CCD reports no stop.
      const solids = contacts.world.agentSolids(id), {links} = contacts.world.committedPose(id)!;
      const finger = solids.find(s => s.link === "right.hand.index.pip" && s.shape === 2)!;
      const thigh = solids.find(s => s.link === "right.hip.pitch" && s.shape === 1)!;
      closest = Math.min(closest, solidGap(finger.solid, links[finger.link]!, thigh.solid, links[thigh.link]!).gap);
      held++;
    }
  }
  expect(held).toBeGreaterThan(32);
  expect(Number.isFinite(closest)).toBe(true);
  expect(closest).toBeGreaterThanOrEqual(0);
  expect(batch.assignments.get(id)).toMatchObject({id: "produce", phase: "deliver"});
  expect(batch.pickupHandoffs).toHaveLength(0);
  expect(start.distanceTo(tray.getWorldPosition(at))).toBeGreaterThan(.5);
  cell.dispose();
}, 120_000);

/** Optimus steps back from the sink after a failed pickup, with the body as the world moved it in a shift: the first step bends the
 * knees and lowers it by ten centimetres. Counts the ticks at which the sweep refuses the arm, and those at which the tray stops it. */
function stepsBackFromSink(cell: MealWorkcell, controller: CommissaryFleetController, contacts: ServiceContacts,
  robot: CommissaryFleetController["robots"][number], frame: ReturnType<CommissaryFleetController["snapshot"]>, hz: number) {
  // Time [s], place, height, then hip, knee and ankle.
  const sinking = [
    [0, 2.2294, 18.252, .9679, .3356, -.6475, .311], [.2, 2.2291, 18.2514, .9652, .3446, -.6673, .3199],
    [.3, 2.2291, 18.2497, .9542, .3836, -.7426, .3555], [.4, 2.2291, 18.2483, .9379, .4367, -.8425, .403],
    [.5, 2.2289, 18.2475, .9184, .4937, -.9498, .4538], [.6, 2.225, 18.2437, .8984, .5505, -1.0482, .4968],
    [.7, 2.2159, 18.2365, .8843, .5946, -1.1113, .5171], [.8, 2.2017, 18.2251, .8767, .6261, -1.141, .512],
  ];
  const {id} = robot, dt = 1 / hz;
  let before = frame, back = 0, refused = 0, onTray = 0;
  for (let tick = 1; tick < 8 * hz && cell["releasing"].has(id); tick++) {
    const t = tick * dt, k = Math.min(sinking.length - 2, sinking.findLastIndex(row => row[0]! <= t));
    const [a, b] = [sinking[k]!, sinking[k + 1]!], u = Math.min(1, (t - a[0]!) / (b[0]! - a[0]!));
    const [, x, y, z, hip, knee, ankle] = a.map((v, i) => v + (b[i]! - v) * u);
    // In the world the robot walks on at a quarter of a metre per second, and stands still while the sweep refuses its arm.
    if (t > .8 && contacts.last!.agents.get(id)!.fraction > .5) back += .25 * dt;
    robot.pose.t = [x!, y! - back, 0];
    robot.joints.world_root = [0, 0, z!];
    robot.joints.leg_angles_rad = {...robot.joints.leg_angles_rad, ...Object.fromEntries(["left", "right"].flatMap(side =>
      [[side + ".hip.pitch", hip!], [side + ".knee", knee!], [side + ".ankle.pitch", ankle!]]))};
    const now = controller.snapshot();
    cell["accept"](before, now);
    const {fraction, contacts: stops} = contacts.last!.agents.get(id)!;
    if (fraction < .5) refused++;
    if (stops.some(c => c.a.link?.includes(".hand.") && c.b.agent === "produce")) onTray++;
    cell["releasingHandle"](cell["workers"](now).find(w => w.id === id)!);
    before = now;
  }
  return {refused, onTray, released: !cell["releasing"].has(id)};
}

test.each([30, 32])("an unheld sink tray lets go of a hand with its bar between finger and thumb at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  try {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage"), dt = 1 / hz;
    cell.start(batch.mode, batch.menu, batch);
    for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot, lot = batch.lots.produce, kg = lot.kg;
    controller.robots = [robot];
    // The default crew's shift in the world, readings six ticks late, from t = 271. The index finger stands below the bar and
    // the thumb above it. The pickup is passed on after eight seconds. Then every step off the finger pressed the thumb into
    // the steel, so the hand stayed and the robot stood in front of the sink for the rest of the shift.
    robot.pose.t = [2.229748569669, 18.251857729605, 0];
    robot.pose.q = [-.000002358880, .000003205368, .707106438717, .707107123644];
    robot.roll_rad = .000001197111; robot.pitch_rad = .000007869037; robot.yaw_rad = 1.570795358166;
    robot.joints.physics = "frankensim-world";
    robot.joints.world_root = [-.000000358106, -.000002667806, .967181420173];
    robot.joints.leg_angles_rad = {"waist.yaw": .000000052005, "waist.pitch": -.220005344476};
    lot.at = "sink";
    localProps["deposited"].set("produce", {at: "sink", pose: {
      p: [2.092986669448, 18.91542567531, .92644261624],
      q: [-.000403167980, .000549280573, .707283114507, .706930075524],
    }});
    const goal: [number, number] = [2.233218404154, 18.254539443235];
    controller.setTaskPath(id, [[...goal, 0]], "Collect washed tray", {yaw: Math.PI / 2, toleranceM: .008});
    robot.task!.holding = true;
    const frame = controller.snapshot(), job = {id: "board", worker: id, phase: "collect", progress: 0, station: "sink"} as const;
    batch.assignments.set(id, job);
    cadFleet.sync(frame.robots, id, null, false);
    const prior = cadFleet.saveWorkGrip(id)!;
    const fingers = [-.773156738281, -.889130249023, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.613227539062, -.542718505859, -.651262207031];
    const arm = (angles: number[]) => expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2,
      angles: [prior.angles[0]!, [...angles, ...fingers]], waistPitch: -.22, waistYaw: 0,
      carryAttitude: [-.124426822692, .162200830263, -.392839855569, .896596734510]})).toBe(true);
    arm([1.1465, -.1186, -.11684, .25877, .51723, -.31889, .4972]);
    localProps.update(batch);
    const cargo = localProps.physical(batch), carrying = new Map([[id, "produce" as const]]);
    contacts.resolve(cadFleet, frame, frame, [], () => {}, cargo, carrying, dt, []);
    const crew = cell["workers"](frame);
    cell["docks"].set(id, goal);
    cell["handStages"].set(id, {key: "board/collect/sink/", step: 7, closing: true});
    cell["claimedTarget"].set(id, cell["target"](job)!);
    cell["ready"].set(id, true);
    cell["stepSeconds"] = dt;
    // The reach as the shift asked for it on each of those ticks.
    contacts.resolve(cadFleet, frame, frame, [], () => arm([1.1695, -.11089, -.11143, .24788, .44151, -.39799, .46484]),
      cargo, carrying, dt, []);
    expect(contacts.last?.agents.get(id)?.fraction).toBeLessThan(.02);
    // The workcell returns the arm to where the sweep let it go.
    arm([1.1465, -.1186, -.11684, .25877, .51723, -.31889, .4972]);
    for (let tick = 0; tick <= 8 * hz && !batch.pickupHandoffs.length; tick++) cell["clearBlockedPickups"](batch, crew, frame, dt);
    expect(batch.pickupHandoffs).toEqual([expect.objectContaining({worker: id, job: "board", fixture: "vessel:produce"})]);
    expect(cell["releasing"].get(id)).toMatchObject({unheld: true, blockedOnVessel: true, unopposedPad: true});
    const near = () => contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .006).filter(c => c.a.link?.includes(".hand."));
    // The finger's normal points down and the thumb's up.
    expect(near().some(c => c.a.link === "left.hand.index.pip" && c.normal[2] < -.8)).toBe(true);
    expect(near().some(c => c.a.link === "left.hand.thumb.ip" && c.normal[2] > .8)).toBe(true);
    const tray = structuredClone(contacts.world.committedPose("produce")?.root);
    const worker = crew.find(w => w.id === id)!;
    for (let tick = 0; tick < 3 * hz && !cell["releasing"].get(id)?.exit; tick++) {
      cell["accept"](frame, frame);
      expect(contacts.last?.agents.get(id)?.contacts.some(c => !c.compliant && c.penetrating)).toBe(false);
      cell["releasingHandle"](worker);
    }
    // Both are off the steel, and the robot is told to step back from the sink.
    expect(near()).toHaveLength(0);
    const exit = cell["releasing"].get(id)?.exit;
    expect(exit).toBeDefined();
    expect(stepsBackFromSink(cell, controller, contacts, robot, frame, hz)).toEqual({refused: 0, onTray: 0, released: true});
    expect(contacts.world.committedPose("produce")?.root).toEqual(tray);
    expect(lot).toMatchObject({at: "sink", holder: null, kg});
  } finally {
    cell.dispose();
  }
});

const caughtAtTheSink = {
  "slid over": {
    // The default crew's shift in the world, readings six ticks late, from t = 280.8. The pickup has been passed on and the hand
    // came up round the bar until the index finger lay on top of it. Opening the hand then pressed that finger into the steel at
    // every tick, and the robot stood in front of the sink for the rest of the shift.
    t: [2.229868276198, 18.250857268919, 0], q: [-.000002346405, .000003202152, .707106478463, .707107083899],
    roll: .000001210206, pitch: .000007846844, yaw: 1.570795470584, root: [-.00000038282, -.000002663851, .96717969657],
    waist: {"waist.yaw": .000000032573, "waist.pitch": -.220005348441},
    tray: {p: [2.092986669448, 18.91542567531, .92644261624], q: [-.000403167980, .000549280573, .707283114507, .706930075524]},
    arm: [.90884, -.13799, -.13, .64003, .38137, -.09442, .55383, -.5937, -.68275, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.52112, -.4139, -.49667],
    stance: [2.229868276198, 18.250857268919], blockedOnVessel: true, clearFinger: undefined, carryAttitude: undefined,
    target: [2.08989, 1.06872, -18.75585], wrist: [-.378576339327, .751346852565, -.176037791742, .511046532441],
    lies: {link: "left.hand.index.pip", side: ([, y, z]: number[]) => y! < -.6 && z! > .7},
  },
  "hooked under": {
    // The default crew's shift on the live page, from t = 456. The waypoint set off the thumb lay 40 mm away, through the bar.
    // Kept off the steel, a step towards it was 1.8 mm, which the arm solver takes for arrived. The hand never moved again.
    t: [2.232259090563, 18.249807296093, 0], q: [-.000002375796, .000003257474, .707106295325, .707107267036],
    roll: .000001246875, pitch: .000007966648, yaw: 1.570794952592, root: [-.000000250469, -.000002687169, .967125638448],
    waist: {"waist.yaw": .000000027028, "waist.pitch": -.220005420946},
    tray: {p: [2.092941294885, 18.915315229812, .926490982264], q: [-.000374398455, .000530202091, .70729442619, .7069187884]},
    arm: [1.2528684, -.1270698, -.1221324, .0907169, .4799277, -.3389259, .4331316, -.6498234, -.7472969, -.9, -1.035, -.9, -1.035,
      -.9, -1.035, -.4898942, -.4193852, -.5032622],
    stance: [2.229350197288, 18.248950973286], blockedOnVessel: false, clearFinger: [2.09386567, 1.10132829, -18.92400957],
    carryAttitude: [-.099211669, .137063672, -.418425763, .892351094],
    target: [2.09205134, 1.12649123, -18.78596606], wrist: [-.340841235723, .734471525629, -.237032687885, .536837344962],
    lies: {link: "left.hand.index.pip", side: ([, , z]: number[]) => z! < -.95},
  },
  "rested on": {
    // The same crew in the world, readings two ticks late, from t = 271.5: here it is the thumb, on top of the bar. The arm kept turning
    // the hand back to how it had held it before the last contacts, and each time that turn pressed the thumb into the steel.
    t: [2.230698418438, 18.249452591237, 0], q: [-.000002348494, .000003200103, .707106666774, .707106895588],
    roll: .000001204356, pitch: .000007846901, yaw: 1.570796003207, root: [-.000000365706, -.000002667226, .967151624519],
    waist: {"waist.yaw": .000000039686, "waist.pitch": -.220005358565},
    tray: {p: [2.092973699646, 18.915422734808, .926483013996], q: [-.000363456721, .000522582037, .707300510427, .706912712262]},
    arm: [1.1557037, -.1167307, -.1255052, .2620142, .445437, -.4301699, .4763915, -.6123169, -.7041644, -.9, -1.035, -.9, -1.035,
      -.9, -1.035, -.5393604, -.4325134, -.5190161],
    carryAttitude: [-.075407738, .137220261, -.425475859, .891321808],
    stance: [2.230756435257, 18.249459771408], blockedOnVessel: false, clearFinger: undefined,
    target: [2.09227663, 1.0839397, -18.77299885], wrist: [-.347892713039, .733318847659, -.23279399671, .535743486175],
    lies: {link: "left.hand.thumb.ip", side: ([, , z]: number[]) => z! > .95},
  },
} as const;
test.each([["slid over", 30], ["slid over", 32], ["hooked under", 30], ["hooked under", 32], ["rested on", 30], ["rested on", 32]] as const)(
  "a finger that %s the bar of an unheld sink tray moves off it at %i Hz", async (how, hz) => {
  const was = caughtAtTheSink[how];
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  try {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage"), dt = 1 / hz;
    cell.start(batch.mode, batch.menu, batch);
    for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot, lot = batch.lots.produce, kg = lot.kg;
    controller.robots = [robot];
    robot.pose.t = [...was.t];
    robot.pose.q = [...was.q];
    robot.roll_rad = was.roll; robot.pitch_rad = was.pitch; robot.yaw_rad = was.yaw;
    robot.joints.physics = "frankensim-world";
    robot.joints.world_root = [...was.root];
    robot.joints.leg_angles_rad = {...was.waist};
    Object.defineProperty(controller, "worldPhysics", {value: {has: (who: string) => who === id, synchronousReadback: false,
      read: () => ({fallen: false, controller: {standing: true}})}});
    lot.at = "sink";
    localProps["deposited"].set("produce", {at: "sink", pose: {p: [...was.tray.p], q: [...was.tray.q]}});
    controller.setTaskPath(id, [[...was.t]], "Withdraw from blocked pickup", {yaw: Math.PI / 2, toleranceM: .035});
    const frame = controller.snapshot();
    cadFleet.sync(frame.robots, id, null, false);
    const prior = cadFleet.saveWorkGrip(id)!;
    expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, waistPitch: -.22, waistYaw: 0,
      angles: [prior.angles[0]!, [...was.arm]], carryAttitude: was.carryAttitude && [...was.carryAttitude]})).toBe(true);
    localProps.update(batch);
    contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map(), dt, []);
    cell["releasing"].set(id, {job: "board", station: "sink", object: "produce", unheld: true, blockedByOwnArm: false,
      blockedOnVessel: was.blockedOnVessel, unopposedPad: true, waistPitch: -.22, clearOfStation: false, stance: [...was.stance], yaw: Math.PI / 2,
      target: new Vector3(...was.target), wristAtRelease: new Quaternion(...was.wrist),
      clearFinger: was.clearFinger && new Vector3(...was.clearFinger)});
    cell["stepSeconds"] = dt;
    const near = () => contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .006).filter(c => c.a.link?.includes(".hand."));
    expect(near().some(c => c.a.link === was.lies.link && was.lies.side(c.normal))).toBe(true);
    const tray = structuredClone(contacts.world.committedPose("produce")?.root);
    const worker = cell["workers"](frame).find(w => w.id === id)!;
    // The thumb that rests on the bar starts a millimetre inside the steel. No part of any hand may go deeper than it was.
    const overlap = () => Math.min(0, ...contacts.world.gapsBetween({agent: id}, {agent: "produce"}, 0).map(c => c.gap_m));
    let deepest = overlap();
    for (let tick = 0; tick < 3 * hz && !cell["releasing"].get(id)?.exit; tick++) {
      cell["accept"](frame, frame);
      expect(overlap()).toBeGreaterThanOrEqual(deepest - 1e-6);
      deepest = overlap();
      if (how !== "rested on") expect(contacts.last?.agents.get(id)?.contacts.some(c => !c.compliant && c.penetrating)).toBe(false);
      cell["releasingHandle"](worker);
    }
    // The hand is off the steel, and the robot is told to step back from the sink and does so without touching anything.
    expect(near()).toHaveLength(0);
    expect(cell["releasing"].get(id)?.exit).toBeDefined();
    // As the body sinks, the upper arm can brush the robot's own trunk for a tick at a time. The tray never stops the hand.
    expect(stepsBackFromSink(cell, controller, contacts, robot, frame, hz)).toMatchObject({onTray: 0, released: true});
    expect(contacts.world.committedPose("produce")?.root).toEqual(tray);
    expect(lot).toMatchObject({at: "sink", holder: null, kg});
  } finally {
    cell.dispose();
  }
});

test.each([[30, "index stop"], [32, "index stop"], [30, "below rim"], [32, "below rim"],
  [30, "above tray"], [32, "above tray"]] as const)(
  "an unheld cooler tray lets the stopped Optimus index withdraw at %i Hz (%s)", async (hz, start) => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const rigid = start !== "index stop", dt = 1 / hz;
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, lot = batch.lots.produce, kg = lot.kg;
  controller.robots = [robot];
  // World, one tick late at t=132.78125. The pickup was passed back at
  // 123.875, but the index stayed against shape 4 of the unheld tray.
  robot.pose.t = [5.297532719, 2.907055627, 0];
  robot.pose.q = [-.000001066096, .000000408199, .999999999999, .000000663413];
  robot.roll_rad = .000000816396; robot.pitch_rad = .000002132192; robot.yaw_rad = 3.141591327;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.000000183291, -.000000172163, .967307203653];
  robot.joints.leg_angles_rad = {"waist.yaw": .000000062895};
  // The rigid-vessel path held the accepted fingers at t124. They cleared
  // the metal by 19 mm, but kept cycling short of a full jaw of clearance.
  if (start === "below rim") {
    // Tick 3965. Lifting immediately under body 20 pins the finger.
    robot.pose.t = [5.297166823, 2.908179508, 0];
    robot.pose.q = [.000001260027, .000000434655, .999999999999, .000000315403];
    robot.roll_rad = .000000869311; robot.pitch_rad = .000002520053; robot.yaw_rad = 3.141592022786;
    robot.joints.world_root = [.000000519462, -.000000196489, .967306520123];
    robot.joints.leg_angles_rad = {"waist.yaw": .000000023728};
  } else if (rigid) {
    robot.pose.t = [5.297235545, 2.907961487, 0];
    // Use the committed body, one world step behind the controller reading.
    robot.pose.q = [.000068110617, .000018430153, .999999997508, .000002484469];
    robot.roll_rad = .000036860644; robot.pitch_rad = .000136221144; robot.yaw_rad = 3.141587687162;
    robot.joints.world_root = [-.000240594758, .000222634631, .967318873943];
    robot.joints.leg_angles_rad = {"waist.yaw": -.000192064778};
  }
  const frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const heldArm = start === "below rim"
    ? [.73144389902, -.08557394286, -.12488073113, .83387404275, -.01699652810, -.69376569352, .38499073134]
    : [.63590514086, -.07923642396, -.13835358560, .98695771760, -.01196607459, -.75126469290, .39483025005];
  const left = rigid ? [...heldArm,
    -.77315673828, -.88913024902, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.61322753906, -.54271850586, -.65126220703] :
    [.39422213127, -.08066579714, -.19163493606, 1.20713685003, .0099952914, -.75033711553, .46002589407,
    -.44422607422, -.51085998535, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.46216308594, -.31734008789, -.38080810547];
  const waistPitch = -.04172334668;
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2,
    angles: [prior.angles[0]!, left], waistPitch, waistYaw: 0})).toBe(true);
  localProps.update(batch);
  // The shift had already opened the walk-in door before reaching for the tray.
  const doors = contacts["moving"];
  if (!doors) throw new Error("The cooler replay requires the physical door");
  for (let i = 0; i < hz * 6; i++) doors.updateHazards(frame, dt, ["walkin_door"]);
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map(), dt, ["walkin_door"]);
  const crew = cell["workers"](frame);
  batch.assignments.set(id, {id: "produce", worker: id, phase: "collect", progress: 0, station: "cooler"});
  expect(batch.passBlockedPickup(id, "vessel:produce", crew)).toBe(true);
  cell["stepSeconds"] = dt;
  cell["releasing"].set(id, {job: "produce", station: "cooler", object: "produce", unheld: true,
    blockedOnVessel: rigid,
    stance: [5.297166823, 2.908179508], yaw: 3.141592023, waistPitch,
    target: new Vector3(4.852493997, 1.113126819, -2.770596892),
    wristAtRelease: new Quaternion(-.34395006918, .92557542118, -.10942977792, -.1141648515)});
  const worker = crew.find(w => w.id === id)!;
  const tray = structuredClone(contacts.world.committedPose("produce")?.root);
  expect(tray).toBeDefined();
  if (rigid) {
    const nearest = contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .048).sort((a,b) => a.gap_m-b.gap_m)[0]!;
    if (start === "below rim") {
      expect(nearest.a.link).toBe("left.hand.index.pip");
      expect(nearest.b.shape).toBe(20);
      expect(nearest.gap_m).toBeCloseTo(.00514, 4);
      expect(nearest.normal[2]).toBeLessThan(-.7);
    } else {
      expect(nearest.a.link).toBe("left.hand.little.pip");
      expect(nearest.b.shape).toBe(4);
      expect(nearest.gap_m).toBeCloseTo(.01902, 4);
      expect(nearest.normal[2]).toBeGreaterThan(.99);
    }
  }
  // An obstacle across the setback must keep the door reserved even
  // once the open jaw clears. Remove it without changing the fitted pose.
  const open = cell["walkMap"], map = controller.map;
  const [x, y] = worker.position;
  const blocked = new KitchenWalkMap(map.room_width_m, map.room_depth_m, [...map.static_aabbs, {
    id: "cooler-exit-cart", min_m: [x + .75, y - .5, 0], max_m: [x + .95, y + .5, 1],
  }], .30, 1.85);
  expect(blocked.clear(worker.position, worker.position)).toBe(true);
  let stops = 0, liftSteps = 0, waiting = 0;
  for (let tick = 0; tick < 2 * hz; tick++) {
    const before = cadFleet.saveWorkGrip(id)!;
    cell["accept"](frame, frame);
    const move = contacts.last?.agents.get(id);
    if (!move) throw new Error("The cooler withdrawal lost the accepted contact frame");
    if (move.fraction < .05 && move.contacts.some(c => c.a.link === "left.hand.index.pip" &&
        c.b.fixture === "vessel:produce" && c.b.shape === 4 && c.normal[2] > .99)) stops++;
    const after = cadFleet.saveWorkGrip(id)!;
    const rise = after.waistPitch! - before.waistPitch!;
    // A partial accepted step linearly blends the same motor angles.
    // Allow only rounding in that interpolation.
    const arm = after.angles[1], previous = before.angles[1];
    if (!arm || !previous) throw new Error("The cooler withdrawal lost the left arm");
    if (rigid) expect(Math.max(...arm.slice(7).map((a, i) =>
      Math.abs(a - left[i + 7]!)))).toBeLessThan(1e-14);
    if (start === "below rim" && tick === 0) {
      expect(rise).toBe(0);
      expect(move.fraction).toBe(1);
      expect(cell["releasing"].get(id)?.liftingOffTray).toBeFalsy();
    }
    if (rise > 1e-8) {
      if (!rigid) expect(stops).toBeGreaterThan(0);
      expect(rise).toBeLessThanOrEqual(.35 * dt + 1e-10);
      expect(Math.max(...arm.map((a, i) => Math.abs(a - previous[i]!)))).toBeLessThan(1e-14);
      liftSteps++;
    }
    expect(move.contacts.some(c => !c.compliant && c.penetrating)).toBe(false);
    cell["walkMap"] = blocked;
    expect(cell["releasingHandle"](worker)).toBe(true);
    expect(cell["releasing"].get(id)).toBeDefined();
    expect(cell["releasing"].get(id)?.exit).toBeUndefined();
    expect(contacts.world.hasCarriedVessel(id)).toBe(false);
    expect(lot).toMatchObject({at: "cooler", holder: null, kg});
    if (contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .048).length) continue;
    if (++waiting <= hz) continue;
    cell["walkMap"] = open;
    cell["releasingHandle"](worker);
    if (cell["releasing"].get(id)?.exit) break;
  }
  if (rigid) expect(stops).toBe(0);
  else expect(stops).toBeGreaterThan(0);
  expect(liftSteps).toBeGreaterThan(1);
  expect(waiting).toBeGreaterThan(hz);
  const exit = cell["releasing"].get(id)?.exit;
  expect(exit).toBeDefined();
  expect(blocked.clear(worker.position, exit!)).toBe(false);
  expect(open.clear(worker.position, exit!)).toBe(true);
  // Even at the near edge of the exit window, the open hand must pass
  // the outer edge of the fitted door before the leaf can swing shut.
  const leaf = cell["options"].scene.getObjectByName("fx_walkin_cooler_14x16_cam_door")!;
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.x + exit![0] - worker.position[0] - .065).toBeGreaterThan(new Box3().setFromObject(leaf, true).max.x);
  expect(contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .048)).toHaveLength(0);
  expect(contacts.world.committedPose("produce")?.root).toEqual(tray);
  expect(contacts.world.hasCarriedVessel(id)).toBe(false);
  expect(lot).toMatchObject({at: "cooler", holder: null, kg});
  if (start === "below rim") {
    // Run the dispatched backstep and subsequent pickup on the ordinary
    // controller. Only a new, opposed grip can move the original tray.
    let packet = frame, cleared = false, held = 0, withdrawing = 0;
    for (let i = 0; i < 165 * hz && !batch.completed.has("produce"); i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      if (cell["releasing"].has(id) && !cleared) {
        withdrawing++;
        expect(contacts.applianceDoors().cooler!).toBeGreaterThan(1);
        expect([...batch.assignments.values()].some(a => a.id === "produce")).toBe(false);
        expect(lot).toMatchObject({at: "cooler", holder: null, kg});
      } else if (!cleared) {
        const body = packet.robots.find(r => r.id === id);
        if (!body) throw new Error("Optimus disappeared before clearing the cooler");
        expect(body.pose_blender_m.x).toBeGreaterThanOrEqual(exit![0] - .065);
        cleared = true;
      }
      if (lot.holder) {
        expect(cleared).toBe(true);
        expect(lot.holder).toMatch(/^chef-/);
        expect(contacts.grasp.opposedPinch(lot.holder, "produce", cadFleet)).toBe(true);
        held++;
      }
    }
    expect(withdrawing).toBeGreaterThan(0);
    expect(cleared).toBe(true);
    expect(held).toBeGreaterThan(hz);
    expect(batch.history).toContainEqual(expect.objectContaining({id: "produce", worker: expect.stringMatching(/^chef-/)}));
    expect(lot).toMatchObject({at: "sink", holder: null, kg});
    expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
    expect(contacts.applianceDoors().cooler!).toBeLessThan(.01);
  }
  cell.dispose();
}, 120_000);

test("a single pad on the cooler bar yields to the cook after a sustained hard shoulder stop", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "one-cook-supply", "minestrone");
  cell.start(batch.mode, batch.menu, batch);
  controller.removeRobot("optimus-01");
  const dog = "quad-arm-01", cook = "chef-prep", tray = localProps.cargo.get("produce")!;
  const origin = tray.getWorldPosition(new Vector3()), at = new Vector3();
  let packet = controller.snapshot(), padStops = 0, selfStops = 0, held = 0, opposed = 0, travelled = 0;
  let dogCleared = false;
  const handle = () => contacts.grasp.handleOf("produce", "quad-arm");
  for (let tick = 0; tick < 165 / STEP_S; tick++) {
    cell.beforeStep(STEP_S, packet);
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    if (tick % 30 === 0) cell.advanceCooking();
    const agents = contacts.last?.agents, motion = agents?.get(dog);
    if (!motion) throw new Error("The cold shift lost the arm-dog's accepted contact frame");
    if (!batch.pickupHandoffs.length && motion.fraction < .02) {
      if (motion.contacts.some(c => c.a.link === QUAD_ARM.fixedPad && c.compliant &&
          c.b.fixture === "vessel:produce" && handle().includes(c.b.shape!))) {
        const far = contacts.world.gapsBetween({agent: dog, link: QUAD_ARM.movingPad}, {agent: "produce", shape: handle()}, .06)[0];
        if (far && far.gap_m > .02) {
          expect(contacts.grasp.opposedPinch(dog, "produce", cadFleet)).toBe(false);
          padStops++;
        }
      }
      if (motion.contacts.some(c => c.a.link === "arm.shoulder.pitch" && c.b.agent === dog &&
          c.b.link === "arm.shoulder.yaw")) selfStops++;
    }
    if (batch.pickupHandoffs.length && !dogCleared && !cell["releasing"].has(dog)) {
      expect(batch.lots.produce).toMatchObject({at: "cooler", holder: null});
      expect(contacts.world.gapsBetween({agent: dog}, {agent: "produce"}, .055)).toHaveLength(0);
      dogCleared = true;
    }
    if (agents?.get(cook)?.carried.produce) {
      expect(batch.lots.produce).toMatchObject({holder: cook});
      held++;
      if (contacts.grasp.opposedPinch(cook, "produce", cadFleet)) opposed++;
      travelled = Math.max(travelled, origin.distanceTo(tray.getWorldPosition(at)));
    }
    if (batch.completed.has("produce") && !cell["releasing"].has(cook)) break;
  }
  expect(padStops).toBeGreaterThan(30);
  expect(selfStops * STEP_S).toBeGreaterThanOrEqual(8);
  expect(dogCleared).toBe(true);
  expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job: "produce", worker: dog})]);
  expect(held).toBeGreaterThan(30);
  expect(opposed).toBe(held);
  expect(travelled).toBeGreaterThan(10);
  expect(batch.history).toContainEqual(expect.objectContaining({id: "produce", worker: cook}));
  expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
  const sinkFixture = stations.sink.fixture;
  expect(contacts.world.restingSupport("produce", null, "fx_" + sinkFixture.replaceAll("-", "_"), .002, .88)).toBeTruthy();
  cell.dispose();
}, 120_000);

const interruptedRinses = [
  ...[30, 32].flatMap(hz => [1, 2].map(lostStage => ({hz, lostStage, wetDelay: undefined}))),
  ...[2, 3].map(wetDelay => ({hz: 30, lostStage: 1, wetDelay})),
];
for (const {hz, lostStage, wetDelay} of interruptedRinses) {
  const floor = wetDelay ? ` on a wet floor with ${wetDelay} ticks of delay` : "";
  test(`Optimus returns under the lost rinse paddle and finishes washing at ${hz} Hz from stage ${lostStage}${floor}`, async () => {
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
    bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
    const fixtures = await asset("world/fixture_twins.json").json();
    const {lab, stations, controller, cadFleet, contacts, cell} = await fittedWorkcell("cold-start");
    const world = new WorldFleet(bindings, worldRobotModels(), fixtures, wetDelay ? {floorZones: parseFloorZones("shift")} : {});
    controller.useWorldPhysics(new DelayedWorldPhysics(world, wetDelay ?? 3));
    controller.armPosture = worker => cadFleet.workArmAngles(worker);

    // ens-a-new/world-s101 at 279.1 s. Rebuild the dock and interrupted wash
    // with the arm down. The log has the palm position but no joint velocities.
    const dt = 1 / hz, id = "optimus-01", yaw = 1.5707943349018312;
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    batch.scaleLabour(1.3927617263512717);
    for (const job of ["board-setup", "water", "base", "produce", "beans"] as const) batch.completed.add(job);
    batch.lots.produce.at = "sink";
    batch.assignments.set(id, {id: "wash", worker: id, phase: "collect", station: "sink", progress: 107.03201508963575});
    const wash = batch.assignments.get(id)!;
    cell.start("hybrid", "minestrone", batch);
    for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
    const robot = controller.robots[0]!;
    // On the wet floor start at the missed station measured in the cold
    // 07c2b7bc shift. The same remaining wash now requires a real replant.
    robot.pose.t = wetDelay ? [2.635104, 18.254791, 0] : [2.586743041101895, 18.275535988650038, 0];
    robot.pose.q = [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)];
    robot.yaw_rad = yaw;
    // A wet-floor slip can retract the hand either on the slide below
    // the lever (stage 1) or with the paddle already engaged (stage 2).
    cell["handStages"].set(id, {key: "wash/collect/sink/", step: lostStage});
    cell["releasing"].set(id, {object: "rinse-sprayer", job: "wash", station: "sink", stance: [2.587, 18.278], yaw});

    let packet = controller.snapshot(), reentered = false, slidUnder = false;
    let washGoal: [number, number, number] | undefined;
    const steel = {fixture: "fx_" + stations.sink.fixture.replaceAll("-", "_")};
    const hand = new Vector3(), rotation = new Quaternion();
    let contactAt: Vector3 | undefined, driftM = 0;
    let slippedOnSlide = false;
    // Allow up to 40 s to recover on a wet floor, plus the actual spray time
    // still owed. A motionless arm must fail before that extra time starts.
    const interruptedAt = wash.progress;
    const checkSink = () => {
      // Check the arm the motors moved, including substeps between
      // camera frames. A clear proposed grip can still hit the rim.
      const hit = world.read(id)!.bumper;
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        throw new Error(`Sink strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
      }
      for (const c of contacts.world.gapsBetween({agent: id}, steel, 0)) {
        expect(c.gap_m).toBeGreaterThanOrEqual(-GRASP_SURFACE_TOLERANCE_M);
      }
    };
    const budgetS = 40 + (wetDelay ? batch.jobSeconds("wash") - interruptedAt : 0);
    for (let tick = 0; tick < budgetS * hz && !batch.completed.has("wash"); tick++) {
      const pressed = contacts.grasp.robotRinseContact(id), prior = wash.progress;
      if (wetDelay && tick === 40 * hz) expect(prior).toBeGreaterThan(interruptedAt);
      const docked = controller.isTaskDocked(id);
      if (slidUnder && !docked && cell["handStages"].get(id)?.step === 1) slippedOnSlide = true;
      // The index can still be pushing while the little finger drifts into
      // the sink. Read the pose that produced this contact, before the next
      // step can start withdrawing the hand.
      if (pressed) {
        washGoal = [...robot.goal_pos_m];
        expect(robot.task?.toleranceM).toBe(.020);
        expect(washGoal[0]).toBeCloseTo(2.587, 6);
        expect(washGoal[1]).toBeCloseTo(18.278, 6);
        expect(cadFleet.readToolFrame(id, hand, rotation)).toBe(true);
        contactAt ??= hand.clone();
        driftM = Math.max(driftM, Math.hypot(hand.x - contactAt.x, hand.z - contactAt.z));
      } else contactAt = undefined;
      cell.beforeStep(dt, packet);
      if (wash.progress > prior) {
        expect(pressed).toBeTruthy();
        expect(docked).toBe(true);
        expect(Math.hypot(robot.pose.t[0] - 2.587, robot.pose.t[1] - 18.278)).toBeLessThanOrEqual(.020);
        expect(slidUnder).toBe(true);
        expect(wash.progress - prior).toBeLessThanOrEqual(dt + 1e-10);
      }
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      checkSink();
      if (slidUnder) continue;
      const task = cell.snapshot()!.assignments.find(a => a.worker === id)!;
      if (tick === 0) {
        expect(task.approachStage).toBe(lostStage);
        expect(task.target).toEqual([2.387, 1.055, -18.865]);
        expect(task.gripErrorM).toBeGreaterThan(.5);
      }
      if (task.approachStage === 0 && task.via) {
        expect(task.handReady).toBe(false);
        reentered = true;
      }
      if (reentered && task.approachStage === 1 && task.via) slidUnder = true;
    }
    expect(reentered).toBe(true);
    if (wetDelay) expect(slippedOnSlide).toBe(true);
    expect(driftM).toBeLessThan(PAD_GIVE_M);
    expect(wash.progress).toBeCloseTo(batch.jobSeconds("wash"), 7);
    expect(batch.history).toContainEqual(expect.objectContaining({id: "wash", worker: id}));
    // A fresh goal at the encoder position makes the legs step while the
    // index is still under the paddle. Follow the accepted arm and feet
    // until both are clear, including the first delayed walking steps.
    expect(washGoal).toBeDefined();
    const rinse = cell["props"].rinse;
    const release = cell["releasing"].get(id)!;
    expect(release.job).toBe("wash");
    let parkedTicks = 0, backSteps = 0;
    let closest = .15, closestPair = "";
    for (let i = 0; i < hz * 20 && cell["releasing"].has(id); i++) {
      expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
      expect([...batch.assignments.values()].some(a => a.id === "board")).toBe(false);
      if (!release.exit) {
        expect(robot.goal_pos_m).toEqual(washGoal!);
        parkedTicks++;
      } else {
        expect(rinse.flowFraction).toBe(0);
        for (const agent of ["rinse-sprayer", "rinse-supply"]) {
          for (const c of contacts.world.gapsBetween({agent: id}, {agent}, closest)) {
            if (c.gap_m < closest) {
              closest = c.gap_m;
              closestPair = `${c.a.link} vs ${agent} at step ${backSteps}`;
            }
          }
        }
        backSteps++;
      }
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      checkSink();
    }
    expect(parkedTicks).toBeGreaterThan(0);
    expect(backSteps).toBeGreaterThan(0);
    expect(cell["releasing"].has(id)).toBe(false);
    expect(robot.pose.t[1]).toBeLessThan(release.stance[1] - .30);
    expect(closest, closestPair).toBeGreaterThan(.048);
    expect(rinse.flowFraction).toBe(0);
    expect(controller.worldFall).toBeNull();
    controller.useWorldPhysics(null);
    cell.dispose();
  }, 120000);
}

test.each([30, 32])("Optimus engages steadyRinse at half the sink dock band and finishes a long delayed rinse without striking the rim at %i Hz", async hz => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell} = await fittedWorkcell("cold-start");
  const world = new WorldFleet(bindings, worldRobotModels(), fixtures, {});
  controller.useWorldPhysics(new DelayedWorldPhysics(world, 1));
  controller.armPosture = worker => cadFleet.workArmAngles(worker);

  // Nominal seed 102 (read-delay 1, labour 1.4769): Optimus holds the rinse
  // paddle for >130 s while 1-tick-delayed neutralPitch sag slides the soles
  // backward. Waiting until 0.8 * 20 mm (16 mm) lets left.wrist.yaw drift back
  // onto the sink rim (y = 18.770) at d = 14.58 mm; engaging steadyRinse at
  // 0.5 * 20 mm (10 mm) arrests the drift with >3 mm of rim margin.
  const dt = 1 / hz, id = "optimus-01", yaw = Math.PI / 2;
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  batch.scaleLabour(1.4768583435163856);
  for (const job of ["board-setup", "water", "base", "produce", "beans"] as const) batch.completed.add(job);
  batch.lots.produce.at = "sink";
  batch.assignments.set(id, {id: "wash", worker: id, phase: "collect", station: "sink", progress: 0});
  cell.start("hybrid", "minestrone", batch);
  for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
  const robot = controller.robots[0]!;
  robot.pose.t = [2.586743041101895, 18.2707, 0];
  robot.pose.q = [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)];
  robot.yaw_rad = yaw;
  cell["handStages"].set(id, {key: "wash/collect/sink/", step: 1});
  cell["releasing"].set(id, {object: "rinse-sprayer", job: "wash", station: "sink", stance: [2.587, 18.278], yaw});

  const steel = {fixture: "fx_" + stations.sink.fixture.replaceAll("-", "_")};
  let packet = controller.snapshot();
  let maxSepM = 0, pressedTicks = 0, steadyTicks = 0;
  try {
    const budgetTicks = Math.ceil((batch.jobSeconds("wash") + 40) * hz);
    for (let tick = 0; tick < budgetTicks && !batch.completed.has("wash"); tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const hit = world.read(id)!.bumper;
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        throw new Error(`Rinse fixture strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
      }
      for (const c of contacts.world.gapsBetween({agent: id}, steel, 0)) {
        expect(c.gap_m).toBeGreaterThanOrEqual(-GRASP_SURFACE_TOLERANCE_M);
      }
      const stage = cell["handStages"].get(id);
      if (stage?.rinseAnchor && contacts.grasp.robotRinseContact(id)) {
        pressedTicks++;
        const sepM = Math.hypot(robot.pose.t[0] - 2.587, robot.pose.t[1] - 18.278);
        maxSepM = Math.max(maxSepM, sepM);
        if (sepM > .010) {
          steadyTicks++;
          const wp = cadFleet.saveWorkGrip(id)?.waistPitch;
          if (wp !== undefined) expect(wp).toBeGreaterThanOrEqual(-.036);
        }
      }
    }
    expect(batch.completed.has("wash")).toBe(true);
    expect(pressedTicks).toBeGreaterThan(Math.floor(batch.jobSeconds("wash") * hz * .95));
    expect(maxSepM).toBeLessThan(.0135);
    expect(steadyTicks).toBeGreaterThan(0);
    for (let i = 0; i < hz * 20 && cell["releasing"].has(id); i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const hit = world.read(id)!.bumper;
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        throw new Error(`Rinse withdrawal strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
      }
    }
    expect(cell["releasing"].has(id)).toBe(false);
    expect(controller.worldFall).toBeNull();
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 180_000);

test("the wet Optimus hand releases the sink while a distant arm-dog takes a fast stride", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const {rinse} = localProps;
  for (const hz of [30, 32]) {
    const dt = 1 / hz, batch = new KitchenMealService(stations, lab, "hybrid", "soup-and-broccoli");
    cell.start("hybrid", "soup-and-broccoli", batch);
    const packet = controller.snapshot(), robot = packet.robots.find(r => r.archetype_id === "optimus")!;
    const dog = packet.robots.find(r => r.archetype_id === "quad-arm")!;
    const dock = [2.529, 18.278] as const, x = 2.52226106, y = 18.27415577, yaw = 1.57071536;
    Object.assign(robot.pose_blender_m, {x, y, yaw});
    const internal = controller.robots.find(r => r.id === robot.id)!;
    internal.pose.t = [x, y, 0]; internal.yaw_rad = yaw;
    controller.setTaskPath(robot.id, [[...dock, 0]], "Rinse", {yaw, toleranceM: .035});
    internal.task!.holding = true;
    expect(controller.isTaskDocked(robot.id)).toBe(true);
    packet.robots = [robot];
    cadFleet.sync(packet.robots, robot.id, null, false);
    // Accepted dock and left arm just before contact in the native 32 Hz kitchen.
    const prior = cadFleet.saveWorkGrip(robot.id)!;
    const left = [.85155962, .05323193, -.09039445, .39477089, .56549118, -.51250575, .37699989,
      -.44422607, -.51085999, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.46216309, -.31734009, -.38080811];
    cadFleet.restoreWorkGrip(robot.id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left], waistPitch: -.035});
    batch.assignments.set(robot.id, {id: "wash", worker: robot.id, station: "sink", phase: "collect", progress: 0});
    cell["docks"].set(robot.id, [...dock]);
    cell["handStages"].set(robot.id, {key: "wash", step: 2});
    cell["claimedTarget"].set(robot.id, rinse.lever.getWorldPosition(new Vector3()));
    cell["stepSeconds"] = dt;
    for (let i = 0; i < 80; i++) {
      rinse.request(dt, contacts.grasp.robotRinseContact(robot.id));
      cell["accept"](packet, packet);
    }
    const wet = contacts.grasp.robotRinseContact(robot.id);
    expect(wet?.a.link).toBe("left.hand.index.pip");
    expect(wet!.gap_m).toBeLessThan(0);
    expect(wet!.gap_m).toBeGreaterThanOrEqual(-PAD_GIVE_M);
    expect(rinse.flowFraction).toBeGreaterThan(0);
    cell.afterStep(packet);
    expect(cell["releasing"].get(robot.id)?.object).toBe("rinse-sprayer");
    batch.assignments.delete(robot.id);
    const worker = cell["workers"](packet).find(w => w.id === robot.id)!;
    // The measured hind-right thigh moved through 0.375 rad in one admitted stride.
    Object.assign(dog.pose_blender_m, {x: 9.92129, y: 1.43128, yaw: 2.94714});
    dog.joints.leg_angles_rad = {...dog.joints.leg_angles_rad, "hind.right.thigh": -.781282};
    const stepped = structuredClone(dog);
    stepped.joints.leg_angles_rad = {...dog.joints.leg_angles_rad, "hind.right.thigh": -.406454};
    const a = {...packet, robots: [robot, dog]}, b = {...packet, robots: [robot, stepped]};
    expect(Math.hypot(x-dog.pose_blender_m.x, y-dog.pose_blender_m.y)).toBeGreaterThan(17);
    for (let i = 0; i < hz && !cell["releasing"].get(robot.id)?.exit; i++) {
      rinse.request(dt, undefined);
      cell["releasingHandle"](worker);
      cell["accept"](i % 2 ? b : a, i % 2 ? a : b);
    }
    expect(rinse.angle).toBe(0);
    expect(rinse.flowFraction).toBe(0);
    expect(cell["releasing"].get(robot.id)?.exit).toBeDefined();
    for (const agent of ["rinse-sprayer", "rinse-supply"]) {
      expect(contacts.world.gapsBetween({agent: robot.id}, {agent}, .048)).toHaveLength(0);
    }
  }
  cell.dispose();
});

test("a recovered Optimus can clear the sink beside the planned exit with both feet down", async () => {
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const fleet = new WorldFleet(bindings, worldRobotModels(), fixtures);
  controller.useWorldPhysics(fleet);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", batch.menu, batch);
  batch.completed.add("produce");
  batch.lots.produce.at = "sink";
  // Rebuild the seated tray and the off-centre step in seed 103. The feet
  // were 116 mm west of the waypoint after the first recovery.
  const tray = new Matrix4().fromArray([
    -.0030468141, -.0026189555, -.999991929, 0, .0006392793, .9999963611, -.0026209149, 0,
    .9999951541, -.0006472596, -.0030451288, 0, 2.0930528023, .926641577, -18.9292062311, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(tray)});
  localProps.update(batch);
  const id = "optimus-01", x = 2.1564537, y = 17.8357833, yaw = Math.PI / 2;
  for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
  const robot = controller.robots[0]!;
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  robot.pose.q = [0, 0, Math.SQRT1_2, Math.SQRT1_2];
  fleet.sync([{id, archetype: robot.archetype_id, x, y, yaw}], []);
  fleet.step(.5);
  const reading = fleet.read(id)!;
  expect(reading.fallen).toBe(false);
  expect(reading.controller.feet.map(f => f.stance)).toEqual([true, true]);
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map(), STEP_S, []);
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [2.27176, 18.24034], yaw,
    exit: [2.27178, 17.78034]});
  expect(contacts.supportsResting("produce", stations.sink.fixture)).toBe(true);
  expect(cell["releasingHandle"](worker)).toBe(true);
  // The relaxed lateral tolerance applies only to this release after the fall at tick 4285.
  cell["releasing"].get(id)!.fellOnExit = true;
  expect(cell["releasingHandle"]({...worker, position: [x, y + .15]})).toBe(true);
  batch.lots.produce.holder = id;
  expect(cell["releasingHandle"](worker)).toBe(true);
  batch.lots.produce.holder = null;
  expect(cell["releasingHandle"](worker)).toBe(false);
  expect(cell["releasing"].has(id)).toBe(false);
  expect(batch.completed.has("wash")).toBe(false);
  controller.useWorldPhysics(null);
  cell.dispose();
}, 30000);

test.each(["first", "repeat"])("Optimus uses the elbow only for a stalled lift on the %s partial wrist stop", async strike => {
  const repeat = strike === "repeat";
  // World seed 103, two ticks of read delay. Just before tick 4100 the
  // open wrist can move partway before touching its own forearm again.
  const {lab, stations, controller, cadFleet, contacts, cell} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", batch.menu, batch);
  batch.completed.add("produce");
  batch.lots.produce.at = "sink";
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, x = 2.27629001, y = 18.24058014, yaw = 1.57078296;
  controller.robots = [robot];
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [-.00000125, .00000794, .96727911];
  robot.joints.leg_angles_rad = {"waist.yaw": -.00008916};
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [.8144133143, .1033221184, -.3601372221, .3132584368, .7081086927, .9465146094,
    -.1836362818, -.33480224609375, -.3850225830078125, -.9, -1.035, -.9, -1.035, -.9, -1.035,
    -.4119091796875, -.242364501953125, -.29083740234375];
  cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left], waistPitch: -.22});
  const hand = new Vector3(), target = new Vector3(2.04337223, 1.15622044, -18.738571);
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.distanceTo(new Vector3(2.04299, 1.08766, -18.79257))).toBeLessThan(.001);
  cell["stepSeconds"] = 1 / 30;
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [x, y], yaw,
    cuffHeight: repeat ? 1.0909900264 : undefined, // Last cuff strike at tick 4097.
    waistPitch: -.22, target, wristAtRelease: new Quaternion(-.39048104, .71848761, -.20388884, .53826522).normalize()});
  cell["accept"](packet, packet);
  const clipped = contacts.last!.agents.get(id)!;
  expect(clipped.fraction).toBeGreaterThan(.2);
  expect(clipped.fraction).toBeLessThan(.7);
  expect(clipped.contacts.some(c => [c.a.link, c.b.link].sort().join("/") === "left.forearm.roll/left.wrist.yaw")).toBe(true);
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  const wrist = {agent: id, link: "left.wrist.yaw"}, cuff = {agent: id, link: "left.forearm.roll"};
  for (let tick = 0; tick < (repeat ? 30 : 1); tick++) {
    cell["accept"](packet, packet);
    if (!repeat) {
      const release = cell["releasing"].get(id)!;
      expect(release.cuffHeight).toBeCloseTo(hand.y, 5);
      expect(release.liftingOffCuff).toBeUndefined();
    }
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
    for (const c of contacts.world.gapsBetween(wrist, cuff, 0)) expect(c.gap_m).toBeGreaterThanOrEqual(-1e-8);
  }
  if (repeat) expect(hand.distanceTo(target)).toBeLessThan(.03);
  cell.dispose();
}, 30000);

test.each([30, 32])("Optimus raises its open hand off the underside of the tray handle at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", batch.menu, batch);
  batch.completed.add("produce");
  batch.lots.produce.at = "sink";

  // Seed 111 at tick 4284. The middle knuckle is still under the crossbar
  // when the open jaw reaches its lateral withdrawal point.
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, x = 2.27109969549, y = 18.24118859393, yaw = 1.57072772723;
  controller.robots = [robot];
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  robot.roll_rad = .0000004639207;
  robot.pitch_rad = .0000857056975;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.000097220092, .000017683225, .96782022342];
  robot.joints.leg_angles_rad = {"waist.yaw": -.072662168216};
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.2054953975, .025669918478, .192289178134, .055906004702, .523814038542, .10929528241,
    .566964815939, -.33480224609375, -.3850225830078125, -.9, -1.035, -.9, -1.035, -.9, -1.035,
    -.4119091796875, -.242364501953125, -.29083740234375];
  // In the world the work grip holds the chest too, so the replay restores the recorded chest turn with the arm.
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, waistPitch: -.22, waistYaw: -.072662168216,
    angles: [prior.angles[0]!, left], carryAttitude: [-.251126819287, .346543981272, -.281888885086, .858709057914]})).toBe(true);
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.distanceTo(new Vector3(1.999070409, 1.049270485, -18.90841126))).toBeLessThan(.00001);
  const tray = new Matrix4().fromArray([
    -.000684059385, -.000391630412, -.999999689344, 0, .000386625641, .999999848469, -.00039189495, 0,
    .999999691292, -.000386893601, -.000683907867, 0, 2.092530189, .92678003589, -18.904013718769, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(tray)});
  localProps.update(batch);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), 1 / hz, []);
  cell["stepSeconds"] = 1 / hz;
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [x, y], yaw,
    waistPitch: -.22, target: new Vector3(2.04572874768, 1.15557217442, -18.71330220397),
    clearFinger: new Vector3(1.99658125322, 1.05881715767, -18.90399979375),
    wristAtRelease: new Quaternion(-.38823051495, .71725802387, -.20533057903, .54097813983).normalize()});
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  const handle = contacts.grasp.handleOf("produce", "optimus");
  const gap = () => contacts.world.gapsBetween({agent: id, link: "left.hand.middle.pip"},
    {agent: "produce", shape: handle}, .1)[0]?.gap_m ?? .1;
  const initialYaw = cadFleet.saveWorkGrip(id)!.waistYaw!;
  cell["accept"](packet, packet);
  const strike = contacts.last!.agents.get(id)!;
  // A controlled replay of the recorded pose. With no turn asked here, the grip slews the chest toward square at its
  // 0.4 rad/s work limit, and the strike accepts the same fraction of that turn as of the arm's motion. (Before the grip
  // held the chest, the strike came at .5402771 and .5845761 of the tick.)
  expect(strike.fraction).toBeCloseTo(hz === 30 ? .5428874 : .5814300, 5);
  expect(cadFleet.saveWorkGrip(id)!.waistYaw!).toBeCloseTo(initialYaw + .4 * strike.fraction / hz, 12);
  expect(strike.contacts.some(c => c.a.link === "left.hand.middle.pip" && c.b.fixture === "vessel:produce" &&
    handle.includes(c.b.shape) && c.normal[2] < -.9)).toBe(true);
  let slidClear = false;
  for (let tick = 1; tick < 4 * hz; tick++) {
    cell["accept"](packet, packet);
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
    expect(contacts.grasp.refusedDepth(id, "produce", cadFleet)).toBeGreaterThanOrEqual(-GRASP_SURFACE_TOLERANCE_M);
    if (hand.x < 1.99658 - .009 && hand.y < 1.07) slidClear = true;
    cell["releasingHandle"](worker);
    if (cell["releasing"].get(id)?.exit) break;
  }
  expect(slidClear).toBe(true);
  expect(hand.y).toBeGreaterThan(1.15557 - .055 / 2);
  expect(gap()).toBeGreaterThan(.055 / 2);
  expect(cell["releasing"].get(id)?.exit).toBeDefined();
  cell.dispose();
});

test.each([30, 32])("an open middle finger leaves the free end of the sink bar at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", batch.menu, batch);
  batch.completed.add("produce");
  batch.lots.produce.at = "sink";

  // World seed 102, tick 4755. The open hand has slid past the planned
  // withdrawal point. Its middle pad is still just above the end of the bar.
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, x = 2.283758525788, y = 18.23854691109, yaw = 1.570633383464;
  controller.robots = [robot];
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  robot.roll_rad = -.0000866496063;
  robot.pitch_rad = .0000635702375;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [-.00001876204676, .00000005360866, .967701636823];
  robot.joints.leg_angles_rad = {"waist.yaw": -.0292089571661};
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.231653660095, .031726661985, .202161072478, .03, .543493426595, .061867333996,
    .570440399129, -.33480224609375, -.3850225830078125, -.9, -1.035, -.9, -1.035, -.9, -1.035,
    -.4119091796875, -.242364501953125, -.29083740234375];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, waistPitch: -.22,
    angles: [prior.angles[0]!, left], carryAttitude: [-.263778538171, .358871767584, -.300999914092, .843226534775]})).toBe(true);
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.distanceTo(new Vector3(1.98422204, 1.047503896, -18.895943866))).toBeLessThan(.00001);
  expect(cadFleet.workContactReached(id, hand, .055)).toBe(true);
  const trayPose = new Matrix4().fromArray([
    -.000811494512, -.000203378885, -.999999650057, 0, .000409195618, .999999895530, -.000203710995, 0,
    .999999587018, -.000409360785, -.000811411205, 0, 2.095040439741, .926725307872, -18.905416409742, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(trayPose)});
  localProps.update(batch);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), 1 / hz, []);
  cell["stepSeconds"] = 1 / hz;
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [x, y], yaw,
    waistPitch: -.22, target: new Vector3(2.0486610276, 1.1559479206, -18.71429390772),
    clearFinger: new Vector3(1.99909449321, 1.05876459272, -18.90536540412),
    wristAtRelease: new Quaternion(-.38500551616, .71835032174, -.21030302879, .53992240541).normalize()});
  const gap = () => contacts.world.gapsBetween({agent: id, link: "left.hand.middle.pip", shape: 2},
    {agent: "produce", shape: 20}, .1)[0]?.gap_m ?? .1;
  expect(gap()).toBeCloseTo(.00029371, 6);
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  let closest = gap();
  for (let tick = 0; tick < 2 * hz; tick++) {
    cell["accept"](packet, packet);
    closest = Math.min(closest, gap());
    expect(contacts.grasp.refusedDepth(id, "produce", cadFleet)).toBeGreaterThanOrEqual(-GRASP_SURFACE_TOLERANCE_M);
  }
  expect(closest).toBeLessThan(0);
  expect(closest).toBeGreaterThanOrEqual(-PAD_GIVE_M - GRASP_SURFACE_TOLERANCE_M);
  expect(gap()).toBeGreaterThan(.055 / 2);
  cell["releasingHandle"](worker);
  expect(cell["releasing"].get(id)?.exit).toBeDefined();
  cell.dispose();
});

test.each([30, 32])("Optimus lifts the empty wrist off its own forearm during the recorded sink release at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", batch.menu, batch);
  batch.completed.add("produce");
  batch.lots.produce.at = "sink";

  // Shipped world, seed 101 at 300 s. Keep the feet planted and replay the
  // accepted encoders, including the two wrist angles at the hard stop.
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, x = 2.2694897719, y = 18.2372154874, yaw = 1.5707961548;
  controller.robots = [robot];
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [0, 0, .9672913739];
  robot.joints.leg_angles_rad = {"waist.yaw": -.0000036862};
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [.8375718645011091, -.09440795918830582, .013474582548620903, .13603142302293697,
    1.1862154206425948, .8730061534507693, -.5591784730739979, -.33480224609375, -.3850225830078125,
    -.9, -1.035, -.9, -1.035, -.9, -1.035, -.4119091796875, -.242364501953125, -.29083740234375];
  cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left], waistPitch: -.22});
  const hand = new Vector3(), target = new Vector3(2.040618048, 1.154787262, -18.70608665);
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.distanceTo(new Vector3(2.035135, 1.041053, -18.769166))).toBeLessThan(.001);
  const trayPose = new Matrix4().fromArray([
    -.0006232811, .0001358888, -.9999997965, 0, .000491416, .9999998701, .0001355825, 0,
    .999999685, -.0004913314, -.0006233478, 0, 2.087052886, .926405373, -18.895890426, 1,
  ]);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(trayPose)});
  localProps.update(batch);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), 1 / hz, []);
  cell["stepSeconds"] = 1 / hz;
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [x, y], yaw,
    waistPitch: -.22, target, wristAtRelease: new Quaternion(-.3937111, .7155337, -.1992952, .5415575).normalize()});
  const solids = contacts.world.agentSolids(id);
  const wrist = solids.find(s => s.link === "left.wrist.yaw" && s.shape === 0)!;
  const forearm = solids.find(s => s.link === "left.forearm.roll" && s.shape === 1)!;
  const gap = () => {
    const links = contacts.world.committedPose(id)!.links;
    return solidGap(wrist.solid, links[wrist.link]!, forearm.solid, links[forearm.link]!).gap;
  };
  expect(gap()).toBeCloseTo(0, 7);
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  let clearButLow = false;
  for (let tick = 0; tick < 2 * hz; tick++) {
    if (hand.y + .055 / 2 < target.y) {
      if (!contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .055 / 2).length) clearButLow = true;
      cell["releasingHandle"](worker);
      expect(cell["releasing"].get(id)?.exit).toBeUndefined();
    }
    cell["accept"](packet, packet);
    expect(gap()).toBeGreaterThanOrEqual(-1e-8);
    expect(contacts.world.gapsBetween({agent: id}, {agent: "produce"}, 0)).toHaveLength(0);
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  }
  expect(hand.distanceTo(target)).toBeLessThan(.03);
  expect(clearButLow).toBe(true);
  cell["releasingHandle"](worker);
  expect(cell["releasing"].get(id)?.exit).toBeDefined();

  // A fresh withdrawal in free space must still follow the unrestricted
  // position solve. Holding the attitude here changed the arm posture at
  // departure and tipped the walking robot in the seed 101 world run.
  const raised = cadFleet.saveWorkGrip(id)!, orientation = new Quaternion();
  expect(cadFleet.readToolFrame(id, hand, orientation)).toBe(true);
  const free = hand.clone().add(new Vector3(0, .008, 0));
  cadFleet.setWorkTarget(id, free, .055, 1 / hz, -.22, {precision: "approach"});
  const expected = cadFleet.saveWorkGrip(id)!.angles[1]!;
  expect(expected).not.toEqual(raised.angles[1]);
  expect(cadFleet.restoreWorkGrip(id, raised)).toBe(true);
  cell["releasing"].set(id, {job: "produce", station: "sink", object: "produce", stance: [x, y], yaw,
    waistPitch: -.22, target: free, wristAtRelease: orientation});
  cell["accept"](packet, packet);
  expect(contacts.last!.agents.get(id)!.fraction).toBe(1);
  expect(cadFleet.saveWorkGrip(id)!.angles[1]).toEqual(expected);
  cell.dispose();
}, 30000);

test("the wet Optimus wrist withdraws past the deposited produce tray before backing off the sink", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const tray = recordedWideProduce();
  // The recorded wet wrist and wide pan belong to the original 229 mm valve mount.
  // Restore its connected tube as well as the moving lever at their measured positions.
  const trigger = localProps.rinse.trigger, feed = localProps.rinse.plumbing.children.at(-1)!;
  trigger.position.z = .229;
  const stand = new Vector3(.32, .153, .229), span = trigger.position.clone().sub(stand);
  feed.position.copy(stand).lerp(trigger.position, .5);
  feed.scale.y = span.length();
  feed.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), span.normalize());
  localProps.cargo.get("produce")!.removeFromParent();
  localProps.root.add(tray);
  localProps.cargo.set("produce", tray);
  const batch = new KitchenMealService(stations, lab, "hybrid", "soup-and-broccoli");
  cell.start("hybrid", batch.menu, batch);
  for (const job of ["board-setup", "base", "produce", "wash"] as const) batch.completed.add(job);
  batch.lots.produce.at = "sink";

  // The chassis, encoders, palm target and settled tray were measured immediately after a browser wash.
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, x = 2.523017706, y = 18.272796103, yaw = 1.570782035;
  controller.robots = [robot];
  robot.pose.t = [x, y, 0];
  robot.yaw_rad = yaw;
  controller.setTaskPath(id, [[x, y, 0]], "Release and retract", {yaw, toleranceM: .035});
  robot.task!.holding = true;
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [.69662982, .07142691, .09757207, .66901917, .54724267, -.80779814, .24420464,
    -.44422607, -.51085999, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.46216309, -.31734009, -.38080811];
  cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left], waistPitch: -.035});
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  expect(hand.distanceTo(new Vector3(2.28925587, 1.01890141, -18.82616751))).toBeLessThan(.002);

  // Slide the tray 18 mm across and 10 mm along the drainboard, keeping its measured support height and tilt.
  tray.position.set(2.098919936 + .018, .924165468, -18.968333621 + .010);
  tray.quaternion.set(.000533920, .706864695, .000645578, .707348289).normalize();
  tray.updateWorldMatrix(true, true);
  localProps["deposited"].set("produce", {at: "sink", pose: kitchenLocalPoseFromThreeMatrix(tray.matrixWorld)});
  localProps.update(batch);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "rinse-sprayer"]]), STEP_S, []);
  const wrist = {agent: id, link: "left.wrist.yaw", shape: 0}, rim = {fixture: "vessel:produce", shape: 24};
  const initial = contacts.world.gapsBetween(wrist, rim, .005);
  expect(initial).toHaveLength(1);
  expect(initial[0]!.gap_m).toBeCloseTo(.003863, 4);
  cell["stepSeconds"] = STEP_S;
  cell["docks"].set(id, [x, y]);
  cell["releasing"].set(id, {job: "wash", station: "sink", object: "rinse-sprayer", stance: [x, y], yaw,
    waistPitch: -.035, target: new Vector3(2.28899814, 1.02237220, -18.73484194)});
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  let blockedAtRim = false;
  for (let tick = 0; tick < 180 && !cell["releasing"].get(id)?.exit; tick++) {
    localProps.rinse.request(STEP_S, undefined);
    cell["releasingHandle"](worker);
    cell["accept"](packet, packet);
    const motion = contacts.last!.agents.get(id)!;
    if (motion.fraction < 1 && motion.contacts.some(c => c.a.link === wrist.link && c.a.shape === wrist.shape &&
      c.b.fixture === rim.fixture && c.b.shape === rim.shape && !c.compliant)) blockedAtRim = true;
    const touching = contacts.world.gapsBetween({agent: id, link: wrist.link}, {fixture: rim.fixture}, 0);
    expect(touching.every(c => c.gap_m >= -1e-7)).toBe(true);
  }
  expect(blockedAtRim).toBe(true);
  expect(cell["releasing"].get(id)?.exit).toBeDefined();
  expect(localProps.rinse.flowFraction).toBe(0);
  for (const agent of ["rinse-sprayer", "rinse-supply"]) {
    expect(contacts.world.gapsBetween({agent: id}, {agent}, .048)).toHaveLength(0);
  }
  cell.dispose();
});

test("the line cook sets the loaded produce tray down past the rinse paddle", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cell, contacts} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "human", "minestrone");
  cell.start(batch.mode, batch.menu, batch);
  const tray = batch.lots.produce;
  let packet = controller.snapshot(), carried = false, longestStop = 0, stopped = 0;
  try {
    for (let tick = 0; tick < 90 / STEP_S && !batch.completed.has("produce"); tick++) {
      cell.beforeStep(STEP_S, packet);
      packet = controller.step(STEP_S, idleCamera);
      cell.afterStep(packet);
      if (tray.holder !== "chef-line") continue;
      carried = true;
      const motion = contacts.last?.agents.get("chef-line");
      const blocked = motion && motion.fraction === 0 && motion.contacts.some(c =>
        c.a.link === "hand_R" && c.b.agent === "rinse-sprayer" && !c.compliant);
      stopped = blocked ? stopped + 1 : 0;
      longestStop = Math.max(longestStop, stopped);
    }
    expect(carried).toBe(true);
    expect(longestStop).toBeLessThan(1 / STEP_S);
    expect(batch.completed.has("produce")).toBe(true);
    expect(tray.at).toBe("sink");
    expect(tray.holder).toBeNull();
  } finally {
    cell.dispose();
  }
}, 180_000);

test("the produce tray's seat at the sink lies in the middle of the band where every rinse jet reaches the food", async () => {
  // Along the counter all seven jets reach the food over only 13 mm. The seat lay 2 mm from one edge of that band: in
  // world physics a set-down 12 mm along the counter from it left two jets striking the pan, and the wash run stopped.
  const {lab, stations, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  Object.assign(batch.lots.produce, {at: "sink", holder: undefined});
  batch.rinseValveOpen = true;
  localProps.update(batch);
  const tray = localProps.cargo.get("produce")!;
  tray.updateWorldMatrix(true, true);
  const seat = tray.position.clone(), {yaw} = stations.sink, c = Math.cos(yaw), s = Math.sin(yaw);
  const coverage = (along: number, across: number) => {
    tray.position.set(seat.x + along * s + across * c, seat.y, seat.z + along * c - across * s);
    tray.updateWorldMatrix(true, true);
    return localProps.rinseCoverage();
  };
  expect(coverage(0, 0)).toBe(1);
  for (const along of [-.005, .005]) for (const across of [-.02, 0, .02]) expect([along, across, coverage(along, across)]).toEqual([along, across, 1]);
  // Past the band's edges a jet strikes the pan.
  for (const along of [-.009, .009]) expect(coverage(along, 0)).toBeLessThan(1);
  cell.dispose();
}, 60_000);

test("the supported knife rack clears the recorded approaches of the washed produce tray", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  cell.start("hybrid", batch.menu, batch);
  const stock = localProps.physical(batch);
  const knife = stock.find(p => p.id === "prep-knife")!.mesh;
  const rack = stock.find(p => p.id === "prep-knife-rest")!.mesh;
  const tray = stock.find(p => p.id === "produce")!.mesh;
  const bench = controller.map.static_aabbs.find(f => f.id === "preptable-prep-3")!;
  const board = controller.map.static_aabbs.find(f => f.id === stations.board.fixture)!;
  const packet = controller.snapshot();
  contacts.resolve(cadFleet, packet, packet, [], () => {}, stock, new Map(), STEP_S, []);
  const seat = contacts.world.restingSupport("prep-knife-rest", null, "fx_preptable_prep_3", .002, .88);
  expect(seat?.b.node).toBe("fx_preptable_prep_3");
  expect(Math.abs(seat!.gap_m)).toBeLessThan(.002);
  const bounds = new Box3().setFromObject(rack, true);
  expect(bounds.min.y).toBeCloseTo(bench.max_m[2], 5);
  bounds.union(new Box3().setFromObject(knife, true));
  expect(bounds.min.x).toBeGreaterThan(bench.min_m[0]);
  expect(bounds.max.x).toBeLessThan(bench.max_m[0]);
  expect(bounds.max.x < board.min_m[0] || bounds.min.x > board.max_m[0]).toBe(true);
  const neighboringTool = controller.map.static_aabbs.find(f => f.id === "knife-prep-1")!;
  expect(bounds.max.x < neighboringTool.min_m[0] || bounds.min.x > neighboringTool.max_m[0]).toBe(true);
  expect(bounds.intersectsBox(new Box3().setFromObject(stock.find(p => p.id === "board-brush")!.mesh, true))).toBe(false);
  expect(-bounds.max.z).toBeGreaterThan(bench.min_m[1]);
  expect(-bounds.min.z).toBeLessThan(bench.max_m[1]);
  const stand = kitchenLocalPoseFromThreeMatrix(rack.matrixWorld);
  const parked = kitchenLocalPoseFromThreeMatrix(knife.matrixWorld);
  const former: RigidPose = {p: [1.321040000208616, 13.941250004172327, 1.067], q: [0, 0, 1, 0]};
  const trial: RigidPose = {p: [1.401040000208616, 13.981250004172327, 1.067], q: [0, 0, 1, 0]};
  const moves: {from: RigidPose; to: RigidPose; shape: number; blade: number; blockedBy: RigidPose}[] = [
    // Two independent optical runs reached the zucchini and the round vegetable at the former rail.
    {from: {p: [1.266148280, 13.827895051, .975706123], q: [.012665613, .019896787, .520887312, .853299542]},
      to: {p: [1.246859774, 13.838111315, .979398965], q: [.017479248, .026048933, .534211313, .844768727]}, shape: 12, blade: 4, blockedBy: former},
    {from: {p: [1.219002730, 13.872029882, .976413981], q: [.019117175, .027248176, .548769744, .835310624]},
      to: {p: [1.206689981, 13.878132227, .996928171], q: [.027175459, .020222067, .558303142, .828945211]}, shape: 14, blade: 4, blockedBy: former},
    // A third approach passed the original pinch point, then caught the blade closer to the dock.
    {from: {p: [1.304044746, 13.938192847, .985722780], q: [.000251180, .000259311, .720310676, .693651497]},
      to: {p: [1.311429217, 13.939829984, .994312173], q: [.022147708, .022947619, .719191500, .694079587]}, shape: 14, blade: 0, blockedBy: trial},
  ];
  const produce = visibleSolids(tray), blade = visibleSolids(knife), foot = visibleSolids(rack);
  const originalProduce = visibleSolids(recordedWideProduce());
  const saddles = rack.children.filter(part => part.name === "magnetic blade rail");
  expect(saddles).toHaveLength(2);
  for (const pad of saddles) {
    const padPose = kitchenLocalPoseFromThreeMatrix(pad.matrixWorld);
    const bearing = visibleSolids(pad).flatMap(s => blade.map(b => solidGap(b, parked, s, padPose)))
      .sort((a, b) => a.gap - b.gap)[0]!;
    expect(Math.abs(bearing.gap)).toBeLessThan(.0015);
    expect(bearing.n[2]).toBeGreaterThan(.88);
  }
  const envelope = new Box3().setFromObject(tray, true).expandByPoint(tray.getWorldPosition(new Vector3()));
  const diameter = envelope.getSize(new Vector3()).length();
  for (const move of moves) {
    const initialGap = solidGap(originalProduce[move.shape]!, move.from, blade[move.blade]!, move.blockedBy).gap;
    expect(initialGap).toBeGreaterThan(0);
    expect(initialGap).toBeLessThan(.0005);
    for (const at of [move.blockedBy, parked]) {
      const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      world.registerAgent(vesselAgentDef("prep-knife", [0, 0, 0], blade));
      world.detachVessel("prep-knife", at);
      if (at === parked) {
        world.registerAgent(vesselAgentDef("prep-knife-rest", [0, 0, 0], foot));
        world.detachVessel("prep-knife-rest", stand);
      }
      world.registerAgent(vesselAgentDef("produce", [0, 0, 0], at === parked ? produce : originalProduce));
      world.setAgentPose("produce", move.from);
      const step = world.resolve([{id: "produce", root: move, links: {body: move}}]).agents.get("produce")!;
      if (at === move.blockedBy) {
        expect(step.fraction).toBeLessThan(1);
        expect(step.contacts.some(c => c.b.fixture === "vessel:prep-knife" &&
          c.a.shape === move.shape && c.b.shape === move.blade)).toBe(true);
      } else {
        const support = world.restingSupport("prep-knife", null, "vessel:prep-knife-rest", .002, .88);
        expect(support?.normal[2]).toBeGreaterThan(.88);
        expect(Math.abs(support!.gap_m)).toBeLessThan(.002);
        expect(step.fraction).toBe(1);
        expect(step.contacts).toHaveLength(0);
      }
    }
    // Bound clearance between the measured poses too. Every point lies within one
    // box diagonal of this tray's origin. 4 tan(angle/4) bounds the angular speed
    // of both slerp and the normalized lerp used for short turns, per unit interval.
    const intervals = 8;
    const turn = new Quaternion(...move.from.q).normalize().angleTo(new Quaternion(...move.to.q).normalize());
    const distance = new Vector3(...move.from.p).distanceTo(new Vector3(...move.to.p));
    const maxTravel = (distance + 4 * Math.tan(turn / 4) * diameter) / intervals;
    let minGap = Infinity;
    for (let n = 0; n <= intervals; n++) {
      const pose = interpolatePose(move, n / intervals);
      for (const [shapes, obstacle] of [[blade, parked], [foot, stand]] as const) {
        for (const a of produce) for (const b of shapes) minGap = Math.min(minGap, solidGap(a, pose, b, obstacle).gap);
      }
    }
    expect(minGap - maxTravel).toBeGreaterThan(.0015);
  }
  cell.dispose();
}, 65_000);

test("the original P50 reach for the washed pan stops its ring finger at the rinse paddle", () => {
  // At 30 Hz the cold-storage shift proposed this link motion after the wash had finished.
  const from: RigidPose = {p: [2.414061853, 18.882624162, 1.082013057],
    q: [.670349542, -.118626782, .293736206, -.671027734]};
  const to: RigidPose = {p: [2.427899077, 18.905075142, 1.073958545],
    q: [.670501208, -.109826352, .325063975, -.657799144]};
  const link = "ring_02_R", worker = "chef-prep", sprayer = "rinse-sprayer";
  const finger: SolidShape = {kind: "hull", points: handModel("p50").bones.find(b => b.name === link)!.vertices};
  const solids = visibleSolids(props.rinse.trigger), paddle = planarPose(2.387, 18.907, Math.PI / 2, 1.059);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent({id: worker, kind: "human", links: [{id: link, shapes: [finger]}]});
  world.registerAgent(vesselAgentDef(sprayer, [0, 0, 0], solids));
  world.setAgentPose(worker, from, {[link]: from});
  world.setAgentPose(sprayer, paddle);
  const stationary = {from: paddle, to: paddle};
  const result = world.resolve([
    {id: worker, root: {from, to: from}, links: {[link]: {from, to}}},
    {id: sprayer, root: stationary, links: {body: stationary}},
  ]).agents.get(worker)!;
  expect(result.fraction).toBe(0);
  const strike = result.contacts.find(c => c.a.link === link && c.b.agent === sprayer && c.b.shape === 1)!;
  expect(strike.gap_m).toBeCloseTo(.000612717, 7);
  // Both endpoints clear the paddle. The ring crosses it between them.
  expect(solidGap(finger, to, solids[1]!, paddle).gap).toBeGreaterThan(.011);
  const swept = interpolatePose({from, to}, .2);
  expect(solidGap(finger, swept, solids[1]!, paddle).gap).toBeCloseTo(-.000142873, 7);
});

test("the P50 fingertip cannot sweep through the seated tray's welded cook bail", () => {
  // A low transfer from the right-hand rail trapped the middle fingertip on this
  // bail. These are the unaccepted 30 Hz hand proposal and the actually seated tray.
  const cargo: RigidPose = {p: [1.754165276, 14.017804445, .933817579],
    q: [.001250951, .000808399, .706084599, .708125922]};
  const from: RigidPose = {p: [1.870455545, 13.911196343, 1.100774425],
    q: [.563154955, .521656995, -.193043427, -.611117592]};
  const to: RigidPose = {p: [1.775905015, 13.877223358, 1.100763119],
    q: [.522006535, .554975964, -.234107749, -.603907625]};
  const link = "middle_03_R", worker = "chef-prep";
  const finger: SolidShape = {kind: "hull", points: handModel("p50").bones.find(b => b.name === link)!.vertices};
  const tray = visibleSolids(recordedWideProduce());
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent({id: worker, kind: "human", links: [{id: link, shapes: [finger]}]});
  world.setAgentPose(worker, from, {[link]: from});
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], tray));
  world.detachVessel("produce", cargo);
  const step = (target: RigidPose) => world.resolve([{id: worker, root: {from, to: from},
    links: {[link]: {from, to: target}}}]).agents.get(worker)!;
  const blocked = step(to);
  expect(blocked.fraction).toBe(0);
  const bail = blocked.contacts.find(c => c.b.fixture === "vessel:produce" && c.b.shape === 24)!;
  expect(bail.a.link).toBe(link);
  expect(bail.gap_m).toBeCloseTo(.000592087, 6);
  const retreat = new Vector3(...from.p).addScaledVector(new Vector3(...bail.normal), .030);
  const clear: RigidPose = {p: retreat.toArray(), q: from.q};
  expect(step(clear).fraction).toBe(1);
  expect(solidGap(finger, clear, tray[bail.b.shape]!, cargo).gap).toBeGreaterThan(.025);
});

test("the released board arm reaches its free gait within each motor's work speed", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell} = await fittedWorkcell();
  for (const hz of [30, 32]) {
    const dt = 1 / hz, batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    cell.start("hybrid", "minestrone", batch);
    const packet = controller.snapshot(), robot = packet.robots.find(r => r.archetype_id === "optimus")!;
    const id = robot.id;
    packet.robots = [robot];
    // Hold the last accepted kitchen chassis frame still to isolate the work-to-gait transition.
    Object.assign(robot.pose_blender_m, {x: 1.895871067, y: 13.111387477, z: -.000138803,
      roll: .000001935, pitch: -.003824330, yaw: 1.571360932,
      quat_xyzw: [.001353170, -.001351038, .707305079, .706905841]});
    robot.joints.gait_phase = 479.292126072;
    robot.joints.waist_yaw_rad = .000000415;
    cadFleet.sync(packet.robots, id, null, false);
    const rig = cadFleet.visuals.get(id)!, initial = cadFleet.saveWorkGrip(id)!;
    // The admitted empty left arm immediately before the board-to-gait transition.
    const left = [.955185957, .026312353, -.030055045, .985488330, .526919853, -.776944549, .547945642,
      -.334802246, -.385022583, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.411909180, -.242364502, -.290837402];
    const speeds = [2.2, 2.2, 2.6, 2.8, 2.6, 2.8, 2.8];
    for (const {link} of rig.posed.filter(p => p.link.name.startsWith("left.hand."))) {
      const coupling = link.name.endsWith(".pip") ? 1.15 : link.name.endsWith("thumb.ip") ? 1.2 : 1;
      speeds.push(3.7 * coupling);
    }
    expect(speeds).toHaveLength(left.length);
    cell["stepSeconds"] = dt;
    cadFleet.restoreWorkGrip(id, {...initial, hand: 1, activeMask: 2, waistPitch: -.374115050, angles: [initial.angles[0]!, left]});
    const minimumFrames = Math.ceil(Math.max(...left.map((angle, i) =>
      Math.abs(angle - initial.angles[1]![i]!) / (speeds[i]! * dt))));
    expect(minimumFrames).toBeGreaterThan(1);
    const chest = rig.posed.find(p => p.link.name === "waist.pitch")!, casing = bodyLinkShapes(chest.link);
    const forearm = rig.posed.find(p => p.link.name === "left.forearm.roll")!;
    const forearmShell = bodyLinkShapes(forearm.link)[0]!;
    let last = cadFleet.saveWorkGrip(id)!, frames = 0;
    while (last.activeMask && frames < hz * 2) {
      cell["accept"](packet, packet);
      const current = cadFleet.saveWorkGrip(id)!;
      expect(contacts.last!.agents.get(id)!.fraction).toBe(1);
      for (const [i, speed] of speeds.entries()) {
        expect(Math.abs(current.angles[1]![i]! - last.angles[1]![i]!)).toBeLessThanOrEqual(speed * dt + 1e-12);
      }
      expect(Math.abs(current.waistPitch! - last.waistPitch!)).toBeLessThanOrEqual(.55 * dt + 1e-12);
      rig.modelRoot.updateWorldMatrix(true, true);
      const chestPose = poseFromThreeMatrix(chest.node.matrixWorld), armPose = poseFromThreeMatrix(forearm.node.matrixWorld);
      for (const piece of casing) expect(solidGap(forearmShell, armPose, piece, chestPose).gap).toBeGreaterThanOrEqual(0);
      last = current;
      frames++;
    }
    expect(last.activeMask).toBe(0);
    expect(frames).toBeGreaterThanOrEqual(minimumFrames);
  }
  cell.dispose();
});

test("the cooler pickup rolls both linings onto the steel without driving the rigid thumb into the handle", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell(true);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start("hybrid", "minestrone", batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
  controller.robots = [robot];
  // The cooler was open at browser tick 335. The thumb's rigid shell was 7.79 µm
  // above the bar, while its lining still had 38.41 µm of air underneath it.
  robot.pose = {t: [5.303068378596, 2.916293497327, 0], q: [0, 0, -.999999796183, .000638462314]};
  robot.yaw_rad = -3.140315728875;
  robot.joints.mech_clock_s = 3.471408135;
  robot.joints.gait_phase = 21.811500588;
  robot.joints.leg_angles_rad = {
    "left.hip.yaw": .048794346, "left.hip.roll": .012751155, "left.hip.pitch": .452502712,
    "left.knee": -.582143796, "left.ankle.pitch": .129644971, "left.ankle.roll": -.012751196,
    "right.hip.yaw": .109891564, "right.hip.roll": -.093251979, "right.hip.pitch": -.233547720,
    "right.knee": -.150821996, "right.ankle.pitch": .384370052, "right.ankle.roll": .093251979,
  };
  controller.setTaskPath(id, [[5.296, 2.9135, 0]], "Collect produce", {yaw: -Math.PI, toleranceM: .008});
  robot.task!.holding = true;
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const grip = cadFleet.saveWorkGrip(id)!;
  const left = [.872914329, -.107422567, -.011808937, .617465016, .517338552, -.634293248, .583449608,
    -.738161496, -.848885720, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.613227539, -.542718506, -.651262207];
  expect(cadFleet.restoreWorkGrip(id, {...grip, hand: 1, activeMask: 2, waistPitch: -.035,
    angles: [grip.angles[0]!, left]})).toBe(true);
  const a = {id: "produce", worker: id, phase: "collect", station: "cooler", progress: 0} as const;
  batch.assignments.set(id, a);
  cell["handStages"].set(id, {key: "produce/collect/cooler/", step: 4, closing: true});
  localProps.update(batch);
  const world = contacts.world, link = "left.hand.thumb.ip";
  let heldSteps = 0, opposedSteps = 0;
  for (let tick = 0; tick < 210 && heldSteps < 5; tick++) {
    cell.beforeStep(1 / 30, packet);
    packet = controller.step(1 / 30, idleCamera);
    cell.afterStep(packet);
    const handles = contacts.grasp.handleOf("produce");
    const robotBar = 20;
    expect(handles).toContain(robotBar);
    const shell = world.gapsBetween({agent: id, link, shape: 1}, {agent: "produce", shape: robotBar}, .02)[0]!;
    expect(shell.gap_m).toBeGreaterThanOrEqual(-1e-7);
    if (tick === 0) {
      expect(shell.gap_m).toBeCloseTo(.00000779, 6);
      const pads = contacts.grasp.pinchWitnesses(id, "produce", cadFleet, .01)!;
      expect(pads.thumb.gap_m).toBeCloseTo(.00003841, 6);
      expect(pads.index.gap_m).toBeLessThan(-.0017);
      expect(batch.lots.produce.holder).toBeNull();
      const probe = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      const hard = world.agentSolids(id).find(s => s.link === link && s.shape === 1)!.solid;
      const bar = world.fixtureSolids("vessel:produce").find(s => s.shape === robotBar)!.solid;
      probe.addFixture("bar", [{shape: bar}]);
      probe.registerAgent({id, kind: "robot", links: [{id: link, shapes: [hard]}]});
      const from = world.committedPose(id)!.links[link]!;
      const to: RigidPose = {p: new Vector3(...from.p).addScaledVector(new Vector3(...shell.normal), -.003).toArray(), q: from.q};
      expect(solidGap(hard, to, bar, null).gap).toBeLessThan(-.002);
      const motion = {from, to}, blocked = probe.resolve([{id, root: motion, links: {[link]: motion}}]).agents.get(id)!;
      expect(blocked.fraction).toBe(0);
      expect(blocked.contacts[0]?.b.fixture).toBe("bar");
    }
    const pinched = contacts.grasp.opposedPinch(id, "produce", cadFleet);
    if (pinched) opposedSteps++;
    if (batch.lots.produce.holder === id) {
      expect(pinched).toBe(true);
      // The loaded tray and robot bar weigh 2.08314443 kg before the three cook grips
      // (right bail, rear-left rack pour knob, and upper-left free-carry knob).
      // Each 17.5 mm faceted knob weighs 21.70575 g, supported by 7.6 mm OD, 1 mm wall tubes.
      const rightTubeM = (.154 + .0047 - .037) + Math.hypot(.022, .0047, .050) - .006;
      const leftTubeM = (.190 - .1585) + Math.hypot(.030, .025, .015) - .006;
      const carryLeftTubeM = (.154 + .0047 - .037) + Math.hypot(.050, .0047, .0465) - .006;
      const supportKg = (rightTubeM + leftTubeM + carryLeftTubeM) * Math.PI * (.0038 ** 2 - .0028 ** 2) * 7900;
      expect(packet.robots[0]!.payload?.mass_kg ?? localProps.loadFor(batch, id)?.kg).toBeCloseTo(2.08314443 + 3 * .02170575 + supportKg, 6);
      heldSteps++;
    }
  }
  expect(heldSteps).toBe(5);
  expect(opposedSteps).toBeGreaterThanOrEqual(120);
  expect(batch.assignments.get(id)?.phase).toBe("deliver");
  cell.dispose();
}, 45_000);

test.each([30, 32])("Optimus leaves the sink with the washed tray although its body sways while it takes the weight at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  try {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage"), dt = 1 / hz;
    cell.start(batch.mode, batch.menu, batch);
    for (const step of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(step);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot, lot = batch.lots.produce;
    controller.robots = [robot];
    // The default crew's shift in the world, readings seven ticks late, from t = 298.7. Taking the tray's weight Optimus sets its
    // feet twice more, sinks by ten centimetres and stands up again. The hand never came closer than 29 mm to the point it lifts to,
    // so the robot stayed, and standing up it pressed its thumb below the rinse supply for the rest of the shift.
    // Time [s], place, height, roll, pitch, yaw, then hip, knee and ankle, left and right, and whether the controller says it stands.
    const body = [
      [0, 2.2353, 18.255, .9672, 0, 0, 1.5708, .336, -.652, .315, .338, -.652, .313, 1],
      [.2, 2.2353, 18.255, .9672, 0, 0, 1.5708, .336, -.652, .315, .338, -.652, .313, 1],
      [.4, 2.2355, 18.2528, .9596, 0, 0, 1.571, .367, -.708, .338, .37, -.71, .336, 0],
      [.6, 2.2362, 18.232, .9327, 0, -.0006, 1.5708, .473, -.868, .396, .477, -.869, .393, 0],
      [.8, 2.2415, 18.2232, .8994, .0002, -.0018, 1.569, .575, -1.038, .463, .578, -1.038, .462, 0],
      [1, 2.2661, 18.2199, .8801, .0002, -.0022, 1.5691, .675, -1.206, .529, .625, -1.12, .493, 0],
      [1.2, 2.2774, 18.2164, .872, -.0005, -.0058, 1.5696, .796, -1.42, .634, .648, -1.15, .507, 0],
      [1.4, 2.2681, 18.2227, .8675, -.0003, .0003, 1.5759, .65, -1.178, .528, .645, -1.175, .526, 0],
      [1.6, 2.253, 18.2229, .8692, 0, .0013, 1.5731, .646, -1.174, .526, .642, -1.171, .525, 0],
      [1.8, 2.2159, 18.2188, .869, -.0006, .0017, 1.5729, .652, -1.174, .517, .686, -1.235, .542, 0],
      [2, 2.1891, 18.2138, .869, -.0004, -.0034, 1.5731, .662, -1.166, .508, .806, -1.44, .64, 0],
      [2.2, 2.1904, 18.2191, .8648, .0002, .0007, 1.5672, .66, -1.187, .523, .659, -1.187, .527, 0],
      [2.4, 2.202, 18.2258, .8671, 0, .0004, 1.57, .647, -1.181, .533, .647, -1.181, .534, 1],
      [2.6, 2.2221, 18.2449, .8679, 0, -.0001, 1.5708, .621, -1.183, .561, .621, -1.183, .561, 1],
      [2.8, 2.2319, 18.2563, .874, 0, -.001, 1.5707, .595, -1.162, .563, .594, -1.159, .562, 1],
      [3, 2.2323, 18.2582, .9016, -.0001, -.0016, 1.5709, .529, -1.036, .505, .529, -1.034, .503, 1],
      [3.2, 2.2326, 18.2554, .935, 0, -.0001, 1.5707, .441, -.86, .417, .442, -.86, .416, 1],
    ];
    const pose = (t: number) => {
      const k = Math.min(body.length - 2, body.findLastIndex(row => row[0]! <= t)), [a, b] = [body[k]!, body[k + 1]!];
      const u = Math.min(1, (t - a[0]!) / (b[0]! - a[0]!)), [, x, y, z, roll, pitch, yaw, ...legs] = a.map((v, i) => v + (b[i]! - v) * u);
      robot.pose.t = [x!, y!, 0];
      robot.roll_rad = roll!; robot.pitch_rad = pitch!; robot.yaw_rad = yaw!;
      robot.joints.world_root = [0, 0, z!];
      robot.joints.leg_angles_rad = {"waist.yaw": 0, "waist.pitch": -.22, ...Object.fromEntries(["left", "right"].flatMap((side, s) =>
        [".hip.pitch", ".knee", ".ankle.pitch"].map((joint, j) => [side + joint, legs[3 * s + j]!])))};
      return a.at(-1) === 1;
    };
    let standing = pose(0);
    robot.joints.physics = "frankensim-world";
    // What the world's controller read in that shift. The body follows the recording, not the orders.
    Object.defineProperty(controller, "worldPhysics", {value: {has: (who: string) => who === id, synchronousReadback: false,
      read: () => ({fallen: false, controller: {standing}})}});
    lot.at = "sink"; lot.holder = id;
    batch.assignments.set(id, {id: "board", worker: id, station: "board", phase: "deliver", progress: 0});
    let before = controller.snapshot();
    cadFleet.sync(before.robots, id, null, false);
    const prior = cadFleet.saveWorkGrip(id)!;
    expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, waistPitch: -.22, waistYaw: 0, angles: [prior.angles[0]!,
      [1.16204, -.09577, -.17844, .24496, .5068, -.3822, .46919, -.77316, -.88913, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.61323, -.54272, -.65126]]})).toBe(true);
    localProps.update(batch);
    // The tray in its recorded place in the hand.
    const vis = cadFleet.visuals.get(id)!;
    vis.modelRoot.updateWorldMatrix(true, true);
    const pelvis: RigidPose = {p: [2.23525, 18.255021, .968155], q: [.50002722, .49997627, .50001967, .49997684]}, tray: RigidPose = {p: [2.093129, 18.915638, .926442], q: [-.00042129, .00057588, .70731944, .7068937]};
    localProps.accept("produce", composePose(poseFromThreeMatrix(vis.modelRoot.matrixWorld), composePose(invertPose(pelvis), tray)));
    contacts.resolve(cadFleet, before, before, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    cell["stepSeconds"] = dt;
    // Backing straight out with the tray still down on its place, the robot pulls it against the edge of the sink.
    const wayOut = () => contacts.world.translationClear(id, [[0, -.6, 0]]);
    expect(wayOut()).toBe(false);
    let left: number | undefined;
    for (let tick = 1; tick * dt < body.at(-1)![0]! && left === undefined; tick++) {
      cell["withdrawing"](cell["workers"](before).find(w => w.id === id)!, batch.assignments.get(id));
      if (cell["withdrawals"].get(id)?.exit) left = tick * dt;
      standing = pose(tick * dt);
      const now = controller.snapshot();
      cell["accept"](before, now);
      before = now;
    }
    // It is told to back out with the tray over that edge, before it stands up straight again.
    expect(left).toBeDefined();
    expect(left!).toBeLessThan(2.27);
    expect(wayOut()).toBe(true);
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    expect(lot).toMatchObject({at: "sink", holder: id});
  } finally {
    cell.dispose();
  }
});

async function fittedWashedTray(hz: number, boardDistanceM?: number) {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot;
  controller.robots = [robot];
  // Seed 124, step 8730. The first knee bend lowers the shoulder with
  // both pads still on the original bar. Use the accepted tray-to-root
  // transform, since the measured pelvis has already started its next step.
  robot.pose.t = [2.236462810103671, 18.24978726835212, 0];
  robot.yaw_rad = 1.570429091302855;
  robot.roll_rad = .000021366090005;
  robot.pitch_rad = .0020713677172;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.0003565201328084, -.005517800621455, .94101821589017];
  robot.joints.leg_angles_rad = {"waist.pitch": -.22143248969808124, "waist.yaw": .00009154585851};
  if (boardDistanceM !== undefined) {
    // The same grip at walking height on the straight approach to the board.
    const [x, y] = stations.board.approach;
    robot.pose.t = [x + .14, y - boardDistanceM, 0];
    robot.joints.world_root[2] -= .11;
    cell["docks"].set(id, [x + .14, y]);
  }
  const dt = 1 / hz, frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.192011443970847, -.08927922972354, -.12454276433237, .47274127527091,
    .53428365056078, -.6157437649553, .58, -.77315673828125, -.8891302490234375,
    -.9, -1.035, -.9, -1.035, -.9, -1.035, -.6132275390625, -.542718505859375, -.65126220703125];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left],
    waistPitch: -.221103515152308, waistYaw: 0, carryAttitude: [-.092970671,.144781772,-.410972434,.895263286]})).toBe(true);
  const pelvis: RigidPose = {p: [2.23676723837,18.2386941996,.94643369621],
    q: [.50060801457,.49941787424,.50048428814,.49948861845]};
  const pan: RigidPose = {p: [2.0946846717,18.922404503,.9761974623],
    q: [.00051222853,-.00172319944,.70558657742,.70862144335]};
  const grip = cadFleet.saveWorkGrip(id)!;
  batch.assignments.set(id, {id: "board", worker: id, station: "board", phase: "deliver", progress: 0});
  batch.lots.produce.at = "sink";
  batch.lots.produce.holder = id;
  localProps.update(batch);
  const vis = cadFleet.visuals.get(id)!;
  vis.modelRoot.updateWorldMatrix(true, true);
  const root = poseFromThreeMatrix(vis.modelRoot.matrixWorld);
  localProps.accept("produce", composePose(root, composePose(invertPose(pelvis), pan)));
  const up = new Vector3(-.7621451277850263, .6456308426430979, .04791262069131391);
  cell["stepSeconds"] = dt;
  cell["carryLocal"].set(id, new Vector3(.6737707413, 1.1083286027, -.1423478706));
  cell["withdrawals"].set(id, {job: "board", source: "sink", stance: [2.2361185037,18.249789212],
    yaw: Math.PI / 2, steps: [new Vector3(2.09206,1.12848,-18.90956)], index: 1, cleared: boardDistanceM !== undefined,
    exit: [2.2361185037,17.689789212], liftHeight: 1.108328602741174, liftGrip: boardDistanceM === undefined ? grip : undefined, loadUpInWrist: up});
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
  const start = contacts.world.committedPose("produce")!.root;
  return {cell, controller, contacts, cadFleet, frame, id, dt, batch, localProps, vis, start, left};
}

for (const path of ["early stride", "rapid descent", "clear"] as const) test.each([30, 32])(
  `Optimus backs the washed tray away at %i Hz (${path})`, async hz => {
  const {cell, controller, contacts, cadFleet, frame, id, dt, batch, localProps, vis, start, left} =
    await fittedWashedTray(hz);
  const wrist = "left.wrist.yaw", cuff = "left.forearm.roll";
  const shell = (name: string) => bodyLinkShapes(vis.posed.find(p => p.link.name === name)!.link);
  const forearm = shell(cuff)[1]!, yoke = shell(wrist)[0]!;
  const inWrist = composePose(invertPose(contacts.world.committedPose(id)!.links[wrist]!), start);
  let shoulder = left[0]!;
  let packet = frame;
  const blocked = path !== "clear";
  let stopped = false;
  for (let i = 1; i <= 2 * hz; i++) {
    const next = controller.snapshot(), reading = next.robots[0]!;
    // Lower the pelvis 90 mm. The shoulder can compensate over one
    // second. A faster bend puts the pan into the steel, at the lip
    // when stepping back and on the drainboard when standing still.
    const drop = .09 * Math.min(1, i * dt / (blocked ? .6 : 1));
    reading.joints.world_root = [.0003565201328084, -.005517800621455, .94101821589017 - drop];
    reading.pose_blender_m.y -= .35 * Math.max(0, i * dt - (path === "early stride" ? 0 : 1));
    cell["accept"](packet, next);
    cell.afterStep(next);
    const move = contacts.last!.agents.get(id)!;
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    expect(move.carried.produce).toBeDefined();
    expect(batch.lots.produce.kg).toBeCloseTo(.8646604553125, 9);
    expect(localProps.loadFor(batch, id)?.kg).toBeCloseTo(2.21738690367, 8);
    const angles = cadFleet.saveWorkGrip(id)!.angles[1]!;
    expect(angles.slice(4)).toEqual(left.slice(4));
    expect(Math.abs(angles[0]! - shoulder)).toBeLessThanOrEqual(.35 * dt + 1e-12);
    expect(angles[0]! + angles[3]!).toBeCloseTo(left[0]! + left[3]!, 10);
    shoulder = angles[0]!;
    const {links} = contacts.world.committedPose(id)!;
    expect(solidGap(forearm, links[cuff]!, yoke, links[wrist]!).gap).toBeGreaterThanOrEqual(0);
    const expected = composePose(links[wrist]!, inWrist);
    const actual = contacts.world.committedPose("produce")!.root;
    expect(new Vector3(...expected.p).distanceTo(new Vector3(...actual.p))).toBeLessThan(GRASP_SURFACE_TOLERANCE_M);
    if (blocked && move.fraction < 1) {
      expect(move.contacts.some(c => c.a.agent === "produce" && !c.compliant &&
        c.b.fixture === "fx_veg_sink_prep_1")).toBe(true);
      stopped = true;
      break;
    }
    expect(move.fraction, JSON.stringify([i,move.contacts[0]])).toBe(1);
    packet = next;
  }
  expect(stopped).toBe(blocked);
  const retreat = start.p[1] - contacts.world.committedPose("produce")!.root.p[1];
  if (blocked) expect(retreat).toBeLessThan(.2);
  else expect(retreat).toBeGreaterThan(.29);
  expect(batch.lots.produce.holder).toBe(id);
  cell.dispose();
}, 30_000);

for (const path of ["clear", "barrier", "late lift"] as const) test.each([30, 32])(
  `Optimus approaches the table with the washed tray at %i Hz (${path})`, async hz => {
  // With the feet already half a metre from the dock the rim is only
  // 14 cm from the table. Forcing this stride must hit the real steel.
  const late = path === "late lift", distance = late ? .50 : .80;
  const {cell, controller, contacts, cadFleet, frame, id, dt, batch, localProps, start} =
    await fittedWashedTray(hz, distance);
  const job = batch.assignments.get(id)!;
  const heightLeft = () => localProps.seatDelta(batch, job, new Vector3())!.y;
  expect(heightLeft()).toBeGreaterThan(.03);
  if (path === "barrier") contacts.world.addFixture("board-barrier", [
    {shape: {kind: "box", c: [start.p[0], start.p[1] + .35, 1.1], half: [.48, .01, .25]}},
  ]);
  let packet = frame, stops = 0;
  for (let tick = 1; tick <= (late ? 3 : 5) * hz; tick++) {
    const next = controller.snapshot();
    next.robots[0]!.pose_blender_m.y += Math.min(distance - .07, tick * dt * .18);
    cell["accept"](packet, next);
    cell.afterStep(next);
    const move = contacts.last!.agents.get(id)!;
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    expect(move.carried.produce).toBeDefined();
    if (path !== "clear" && move.fraction < 1) {
      const obstacle = late ? "fx_preptable_prep_3" : "board-barrier";
      expect(move.contacts.some(c => !c.compliant && c.a.agent === "produce" && c.b.fixture === obstacle)).toBe(true);
      stops++;
      if (late) break;
    } else expect(move.fraction, JSON.stringify([tick, move.contacts[0]])).toBe(1);
    packet = next;
  }
  expect(batch.lots.produce.holder).toBe(id);
  expect(batch.completed.has("board")).toBe(false);
  const advance = contacts.world.committedPose("produce")!.root.p[1] - start.p[1];
  if (path !== "clear") {
    expect(stops).toBeGreaterThan(late ? 0 : hz);
    expect(advance).toBeLessThan(.30);
  } else {
    expect(advance).toBeGreaterThan(.65);
    expect(heightLeft()).toBeLessThan(-.02);
  }
  cell.dispose();
}, 30_000);

test("the loaded board approach keeps its precision dock clear on both sides of the final turn", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {cell, controller, id, dt, frame, cadFleet} = await fittedWashedTray(32, .50);
  const robot = controller.robots[0]!;
  const fleet = new WorldFleet(bindings, worldRobotModels(), fixtures);
  controller.useWorldPhysics(fleet);
  controller.armPosture = worker => cadFleet.workArmAngles(worker);
  try {
    fleet.sync([{id, archetype: robot.archetype_id, x: robot.pose.t[0], y: robot.pose.t[1], yaw: robot.yaw_rad}], []);
    expect(fleet.has(id)).toBe(true);
    cell.beforeStep(dt, frame);
    const task = robot.task!;
    expect(task.toleranceM, robot.goal_waypoint).toBe(.008);
    const face = controller.map.static_aabbs.find(b => b.id === "preptable-prep-3")!.min_m[1];
    // At the last step the empty thumb can meet the front of the steel
    // before the knees finish rising. Only draw back the free shoulder.
    expect(robot.payload?.mass_kg).toBeCloseTo(2.21738690367, 8);
    const work = cadFleet.workArmAngles(id)!;
    const walk = controller["worldArmPosture"](robot, fleet, false, true)!;
    const dock = controller["worldArmPosture"](robot, fleet, true, false)!;
    expect(walk).toEqual(work);
    expect(dock).toMatchObject(work);
    expect(dock["right.shoulder.pitch"]).toBeLessThan(0);
    for (const delay of [0, 1, 2, 3]) {
      const feedback = new DelayedWorldPhysics(fleet, delay);
      const planted = controller["worldArmPosture"](robot, feedback, true, false)!;
      expect(planted).toMatchObject(work);
      expect(planted["right.shoulder.roll"]).toBe(dock["right.shoulder.roll"]);
      expect(planted["right.shoulder.pitch"]).toBe(delay ? undefined : dock["right.shoulder.pitch"]);
    }
    const thumbGap = (pitch: number, wet = false) => {
      // The pelvis at the first thumb impact in the zero-delay supply run.
      const r = controller.snapshot().robots[0]!;
      r.pose_blender_m.x = 1.844;
      r.pose_blender_m.y = 13.348;
      r.pose_blender_m.yaw = Math.PI / 2;
      r.joints = {...r.joints, physics: "frankensim-world", world_root: [0, 0, .908],
        leg_angles_rad: {...dock, "right.shoulder.pitch": pitch}};
      if (wet) {
        // D3, tick 12473. The bumper recorded 1540 N on the right thumb
        // at y=13.73398. Replay the chain with only shoulder pitch changed.
        Object.assign(r.pose_blender_m, {x: 1.8987832, y: 13.3224226, yaw: 1.5747887, roll: .0061123, pitch: -.0046854});
        r.joints.world_root = [0, 0, .8851525];
        r.joints.leg_angles_rad = {
          "waist.yaw": -.0084752, "waist.pitch": -.2707545,
          "right.shoulder.pitch": pitch, "right.shoulder.roll": -.0961047, "right.shoulder.yaw": .003877,
          "right.elbow": .2995537, "right.forearm.roll": -.0919242, "right.wrist.pitch": .2853474,
          "right.wrist.yaw": .0045831, "right.hand.thumb.cmc": .4924978, "right.hand.thumb.mcp": .2139993,
          "right.hand.thumb.ip": .2613253,
        };
      }
      cadFleet.sync([r], id, null, false);
      cadFleet.group.updateMatrixWorld(true);
      const thumb = cadFleet.visuals.get(id)!.posed.find(p => p.link.name === "right.hand.thumb.cmc")!;
      return face + new Box3().setFromObject(thumb.node, true).min.z;
    };
    expect(thumbGap(.24)).toBeLessThan(0);
    expect(thumbGap(dock["right.shoulder.pitch"]!)).toBeGreaterThan(0);
    // The distant observation above must not enable a late shoulder
    // command. Once inside the final stance, keep it through unloading.
    const [x, y] = robot.goal_pos_m;
    fleet.sync([{id, archetype: "optimus", x, y, yaw: task.dockYaw, spawnSeq: 1}], []);
    const delayed = new DelayedWorldPhysics(fleet, 3);
    const near = delayed.read(id)!;
    expect(Math.hypot(near.station[0] - x, near.station[1] - y)).toBeLessThan(.15);
    const posture = () => controller["worldArmPosture"](robot, delayed, true, false)!;
    const loaded = posture();
    expect(loaded).toEqual(dock);
    expect(thumbGap(.6841885, true)).toBeLessThan(0);
    expect(thumbGap(loaded["right.shoulder.pitch"]!, true)).toBeGreaterThan(0);
    controller.setPayload(id, 0);
    expect(posture()).toEqual(loaded);
    expect(controller["worldArmPosture"](robot, delayed, false, true)).toEqual(work);
    controller.setTaskPath(id, [[x, y, 0]], "Empty approach", {yaw: task.dockYaw, toleranceM: .008});
    expect(posture()).toEqual(work);
    const body = ARCHETYPE_CATALOG.optimus!;
    for (const yaw of [task.dockYaw - .035, task.dockYaw + .035]) {
      const front = robot.goal_pos_m[1] + task.toleranceM +
        Math.abs(Math.sin(yaw)) * body.hull_half_len_m + Math.abs(Math.cos(yaw)) * body.hull_half_wid_m;
      expect(front).toBeLessThanOrEqual(face + 1e-12);
    }
    expect(cell["ready"].get(id)).not.toBe(true);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 30_000);

test("Optimus waits for the measured waist after its open hand clears the board", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const world = new WorldFleet(bindings, worldRobotModels(), await asset("world/fixture_twins.json").json());
  const delayed = new DelayedWorldPhysics(world, 3);
  const {lab, stations, controller, cadFleet, cell} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot;
  controller.robots = [robot];
  controller.useWorldPhysics(delayed);
  try {
    // The accepted open left hand at the D3 board. The original retreat
    // started as the waist was coming up from -.334 rad.
    const stance: [number, number] = [1.895, 13.24354], yaw = Math.PI / 2;
    robot.pose.t = [...stance, 0];
    robot.yaw_rad = yaw;
    const packet = controller.snapshot();
    cadFleet.sync(packet.robots, id, null, false);
    const grip = cadFleet.saveWorkGrip(id)!;
    const left = [.989412, -.115512, .493916, .914928, -.323862, -.767459, .042480,
      -.334802, -.385023, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.411909, -.242365, -.290837];
    const target = new Vector3();
    const pose = (waistPitch: number) => {
      expect(cadFleet.restoreWorkGrip(id, {...grip, hand: 1, activeMask: 2, angles: [grip.angles[0]!, left], waistPitch})).toBe(true);
      expect(cadFleet.readToolFrame(id, target, new Quaternion())).toBe(true);
      expect(cadFleet.workContactReached(id, target, .055)).toBe(true);
      delayed.posture(id, optimusDockPosture(cadFleet.workArmAngles(id), 0, "reach"));
    };
    delayed.sync([{id, archetype: "optimus", x: stance[0], y: stance[1], yaw}], []);
    delayed.stance(id, [...stance, yaw]);
    const worker = cell["workers"](packet).find(w => w.id === id)!;
    cell["releasing"].set(id, {job: "board", station: "board", object: "produce", stance, yaw, target});
    const release = cell["releasing"].get(id)!;
    pose(-.20);
    delayed.read(id);
    for (let i = 0; i < 45; i++) delayed.step(.032);
    expect(delayed.read(id)?.angles["waist.pitch"]).toBeLessThan(-.15);
    cell["releasingHandle"](worker);
    expect(release.liftingPastEnd).toBe(true);
    expect(release.exit).toBeUndefined();
    pose(0);
    // Only the command is upright. The last observation is still bent.
    cell["releasingHandle"](worker);
    expect(release.exit).toBeUndefined();
    for (let tick = 0; tick < 120 && !release.exit; tick++) {
      delayed.step(.032);
      expect(world.read(id)?.fallen).toBe(false);
      cell["releasingHandle"](worker);
    }
    expect(release.exit).toBeDefined();
    const measured = delayed.read(id);
    if (!measured) throw new Error("Missing board exit reading");
    const {standing, feet} = measured.controller;
    expect(standing).toBe(true);
    expect(feet.filter(f => f.stance && f.fz > 0)).toHaveLength(2);
    expect(Math.abs(measured.angles["waist.pitch"]!)).toBeLessThanOrEqual(.015);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 30_000);

test.each([30, 32])("Optimus plants with a full tray before lowering to the board at %i Hz", async hz => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, cell, contacts, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, dt = 1 / hz, lot = batch.lots.produce, kg = lot.kg;
  controller.robots = [robot];
  // Seed 124. At tick 12474 the carried pose belongs to the previous
  // station reading. The last step has ended but the knees are bent.
  robot.pose.t = [1.89416234938, 13.24203239482, 0];
  robot.yaw_rad = 1.56400969841469;
  robot.roll_rad = .0005782528016;
  robot.pitch_rad = -.0000374702046;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [-.03194525068, -.04211100968, .867653934026];
  robot.joints.world_settled = true;
  robot.joints.leg_angles_rad = {"waist.pitch": -.2252874669, "waist.yaw": 0};
  const dock: [number, number] = [1.895, 13.243539443235015];
  controller.setTaskPath(id, [[...dock, 0]], "Set down", {yaw: Math.PI / 2, toleranceM: .008});
  robot.task!.holding = true;
  cell["docks"].set(id, dock);
  let frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.58594864746, -.08303216757, -.17470917381, .03, .57542500232, -.56402844759,
    .57247993966, -.77315673828, -.88913024902, -.9, -1.035, -.9, -1.035, -.9, -1.035,
    -.61322753906, -.54271850586, -.65126220703];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left],
    waistPitch: -.22620483246, waistYaw: 0, carryAttitude: [-.092970671,.144781772,-.410972434,.895263286]})).toBe(true);
  batch.assignments.set(id, {id: "board", worker: id, station: "board", phase: "deliver", progress: 0});
  lot.at = "sink"; lot.holder = id;
  localProps.update(batch);
  localProps.accept("produce", {p: [1.69185394156, 13.92891682467, .9804938511],
    q: [.021340748159,.020156956125,.722365327696,.690888270946]});
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  cell["carryLocal"].set(id, cadFleet.visuals.get(id)!.container.worldToLocal(hand));
  cell["withdrawals"].set(id, {job: "board", source: "sink", stance: [2.23646,18.24979],
    yaw: Math.PI / 2, steps: [], index: 0, cleared: true,
    loadUpInWrist: new Vector3(-.762145127785, .645630842643, .047912620691)});
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
  let carried = 0, supported = false, opening = false, departed = false;
  let backstepS = 0;
  const initialLean = cadFleet.saveWorkGrip(id)!.waistPitch!;
  let previousLean = initialLean;
  try {
    for (let tick = 0; tick < hz * 14; tick++) {
      cell.beforeStep(dt, frame);
      if (batch.completed.has("board")) {
        // Unloading changes the balance point, not the authored footholds.
        const release = cell["releasing"].get(id);
        if (release?.target && !release.exit) {
          expect(robot.goal_pos_m).toEqual([...dock, 0]);
          opening = true;
        }
        if (release?.exit && !departed) {
          expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
          expect(cadFleet.workContactReached(id, hand, .055)).toBe(true);
          const gaps = contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .4);
          expect(gaps.length).toBeGreaterThan(0);
          expect(Math.min(...gaps.map(c => c.gap_m))).toBeGreaterThanOrEqual(.055 / 2);
          departed = true;
        }
        if (release?.exit) {
          // The first step out of the wet D2 board dock returned the
          // standing pelvis to walking height with the hand over steel.
          backstepS += dt;
          robot.joints.world_root = [0, 0, .9673 - .10 * Math.min(1, backstepS / .4)];
        }
        frame = controller.step(dt, idleCamera);
      } else {
        // Replay the rise to standing height, then let the normal
        // controller open the hand and walk away after set-down.
        const rise = Math.max(0, Math.min(1, (tick * dt - .4) / .85));
        robot.joints.world_root = [-.03194525068 * (1 - rise), -.04211100968 * (1 - rise),
          .867653934026 + (.9673 - .867653934026) * rise];
        const next = controller.snapshot();
        cell["accept"](frame, next);
        frame = next;
      }
      cell.afterStep(frame);
      const move = contacts.last!.agents.get(id)!;
      const lean = cadFleet.saveWorkGrip(id)!.waistPitch!;
      if (tick * dt < 1.25) {
        expect(controller.isTaskDocked(id)).toBe(true);
        expect(Math.abs(lean - initialLean)).toBeLessThan(.01);
        expect(cell["ready"].get(id)).toBe(false);
        expect(batch.completed.has("board")).toBe(false);
      }
      if (!batch.completed.has("board")) expect(move.carried.produce).toBeDefined();
      if (move.carried.produce) {
        carried++;
        expect(Math.abs(lean - previousLean)).toBeLessThanOrEqual(.15 * dt + 1e-10);
        expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
        if (cell["ready"].get(id)) {
          expect(contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)).toBe(true);
          supported = true;
        }
      }
      previousLean = lean;
      if (batch.completed.has("board") && !cell["releasing"].has(id)) break;
    }
    expect(carried).toBeGreaterThan(hz);
    expect(supported).toBe(true);
    expect(opening).toBe(true);
    expect(departed).toBe(true);
    expect(backstepS).toBeGreaterThan(.4);
    expect(batch.pickupHandoffs).toHaveLength(0);
    expect(batch.history).toContainEqual(expect.objectContaining({id: "board", worker: id}));
    const last = contacts.last!.agents.get(id)!;
    expect(cell["releasing"].has(id), JSON.stringify([cell["releasing"].get(id), last.fraction, last.contacts[0]])).toBe(false);
    expect(lot).toMatchObject({at: "board", holder: null, kg});
    expect(contacts.supportsResting("produce", stations.board.fixture)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 90_000);

test("Optimus scales its final sub-millimetre board descent instead of stalling at 0.172 mm above the board", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, cell, contacts, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, dt = 1 / 30, lot = batch.lots.produce;
  const boardFixture = "fx_" + stations.board.fixture.replaceAll("-", "_");
  controller.robots = [robot];
  const dock: [number, number] = [1.895, 13.243539443235015];
  robot.pose.t = [1.89416234938, 13.24203239482, 0];
  robot.yaw_rad = 1.56400969841469;
  robot.roll_rad = .0005782528016;
  robot.pitch_rad = -.0000374702046;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [-.03194525068, -.04211100968, .867653934026];
  robot.joints.world_settled = true;
  robot.joints.leg_angles_rad = {"waist.pitch": -.2252874669, "waist.yaw": 0};
  controller.setTaskPath(id, [[...dock, 0]], "Set down", {yaw: Math.PI / 2, toleranceM: .008});
  robot.task!.holding = true;
  cell["docks"].set(id, dock);
  let frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const left = [1.58594864746, -.08303216757, -.17470917381, .03, .57542500232, -.56402844759,
    .57247993966, -.77315673828, -.88913024902, -.9, -1.035, -.9, -1.035, -.9, -1.035,
    -.61322753906, -.54271850586, -.65126220703];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left],
    waistPitch: -.22620483246, waistYaw: 0, carryAttitude: [-.092970671,.144781772,-.410972434,.895263286]})).toBe(true);
  const assign = {id: "board", worker: id, station: "board", phase: "deliver", progress: 0} as const;
  batch.assignments.set(id, assign);
  lot.at = "sink"; lot.holder = id;
  localProps.update(batch);
  localProps.accept("produce", {p: [1.69185394156, 13.92891682467, .9804938511],
    q: [.021340748159,.020156956125,.722365327696,.690888270946]});
  const hand = new Vector3();
  expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
  cell["carryLocal"].set(id, cadFleet.visuals.get(id)!.container.worldToLocal(hand));
  const up = new Vector3(-.762145127785, .645630842643, .047912620691);
  cell["withdrawals"].set(id, {job: "board", source: "sink", stance: [2.23646,18.24979],
    yaw: Math.PI / 2, steps: [], index: 0, cleared: true, loadUpInWrist: up});
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
  expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
  try {
    // Replay the stand rise and normal descent until within 2 mm of the board, then position the
    // coupled robot+tray at 0.172 mm (the exact Linux delayed-board stall clearance).
    let support = contacts.world.restingSupport("produce", null, boardFixture, .002, .88);
    for (let i = 0; i < 450 && !support; i++) {
      cell.beforeStep(dt, frame);
      const rise = Math.max(0, Math.min(1, (i * dt - .4) / .85));
      robot.joints.world_root = [-.03194525068 * (1 - rise), -.04211100968 * (1 - rise),
        .867653934026 + (.9673 - .867653934026) * rise];
      const next = controller.snapshot();
      cell["accept"](frame, next);
      frame = next;
      cell.afterStep(frame);
      if (cell["releasing"].has(id)) break;
      support = contacts.world.restingSupport("produce", null, boardFixture, .002, .88);
    }
    expect(support).not.toBeNull();
    // Place the tray and robot rigidly at gap = 0.000172 m above the board surface.
    const dz = .000172 - support!.gap_m;
    robot.joints.world_root = [robot.joints.world_root![0], robot.joints.world_root![1], robot.joints.world_root![2] + dz];
    cell["withdrawals"].get(id)!.drainboardStance = {height: robot.joints.world_root[2], stableS: .5};
    const trayBefore = contacts.world.committedPose("produce")!.root;
    localProps.accept("produce", {
      p: [trayBefore.p[0], trayBefore.p[1], trayBefore.p[2] + dz],
      q: [...trayBefore.q],
    });
    const stuckFrame = controller.snapshot();
    cadFleet.sync(stuckFrame.robots, id, null, false);
    const stuckGrip = cadFleet.saveWorkGrip(id)!;
    contacts.resolve(cadFleet, stuckFrame, stuckFrame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
    const atStall = contacts.world.restingSupport("produce", null, boardFixture, .002, .88)!;
    expect(atStall.gap_m).toBeCloseTo(.000172, 5);
    expect(localProps.nearSeat(batch, assign)).toBe(true);
    expect(contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)).toBe(false);
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);

    // Planted negative: a fixed -0.4 mm levelWorkLoad step overshoots into fx_board_prep_1 and gets
    // clipped before reaching 0.1 mm support.
    cadFleet.levelWorkLoad(id, up, dt, -.0004);
    const fixedNext = controller.snapshot();
    contacts.resolve(cadFleet, stuckFrame, fixedNext, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
    const fixedMove = contacts.last!.agents.get(id)!;
    expect(fixedMove.fraction).toBeLessThan(1);
    expect(fixedMove.contacts.some(c => !c.compliant && c.a.agent === "produce" && c.b.fixture === boardFixture && c.normal[2] >= .88)).toBe(true);
    // Restore the exact pre-stall pose (simulating the fraction === 0 refusal observed on Linux).
    cadFleet.restoreWorkGrip(id, stuckGrip);
    localProps.accept("produce", {
      p: [trayBefore.p[0], trayBefore.p[1], trayBefore.p[2] + dz],
      q: [...trayBefore.q],
    });
    frame = stuckFrame;
    contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
    // Inject a synthetic board-blocked last move to verify the boardBlocked scaling path too.
    contacts.last!.agents.get(id)!.fraction = 0;
    contacts.last!.agents.get(id)!.contacts = fixedMove.contacts;
    expect(contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)).toBe(false);

    // Positive observable: MealWorkcell scales the sub-mm descent below the live clearance and seats
    // inside the unchanged 0.1 mm tolerance without getting refused.
    let seated = false;
    const trace: string[] = [];
    for (let tick = 0; tick < 20; tick++) {
      cell.beforeStep(dt, frame);
      const next = controller.snapshot();
      cell["accept"](frame, next);
      frame = next;
      cell.afterStep(frame);
      const sNow = contacts.world.restingSupport("produce", null, boardFixture, .003, .88);
      const sd = localProps.seatDelta(batch, assign, new Vector3());
      trace.push(`t=${tick} f=${contacts.last!.agents.get(id)!.fraction.toFixed(3)} g=${sNow ? (sNow.gap_m * 1e3).toFixed(4) : "null"}mm sd=${sd ? `[${(sd.x*1e3).toFixed(1)},${(sd.y*1e3).toFixed(1)},${(sd.z*1e3).toFixed(1)}]` : "null"} near=${localProps.nearSeat(batch, assign)} sup=${contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)} rdy=${cell["ready"].get(id)}`);
      expect(contacts.last!.agents.get(id)!.fraction).toBeGreaterThan(0.5);
      if (cell["ready"].get(id) && contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)) {
        seated = true;
        break;
      }
    }
    expect(seated, trace.join("\n")).toBe(true);
    expect(cell["releasing"].has(id)).toBe(true);
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 90_000);

for (const scenario of ["drift-within-dock-off", "never-entered-8mm", "beyond-20mm-dock-off"] as const) {
  test(`Optimus board set-down handles planted lean drift (${scenario})`, async () => {
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const {lab, stations, controller, cadFleet, cell, contacts, localProps} = await fittedWorkcell("cold-start");
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    cell.start(batch.mode, batch.menu, batch);
    for (const job of ["board-setup", "produce", "water", "base", "beans", "dry", "wash"] as const) batch.completed.add(job);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
    const {id} = robot, hz = 32, dt = 1 / hz, lot = batch.lots.produce, kg = lot.kg;
    controller.robots = [robot];
    const dock: [number, number] = [1.895, 13.243539443235015];
    const shiftY = scenario === "never-entered-8mm" ? -.0105 : 0;
    const baseY = 13.24203239482 + shiftY;
    robot.pose.t = [1.89416234938, baseY, 0];
    robot.yaw_rad = 1.56400969841469;
    robot.roll_rad = .0005782528016;
    robot.pitch_rad = -.0000374702046;
    robot.joints.physics = "frankensim-world";
    robot.joints.world_root = [-.03194525068, -.04211100968, .867653934026];
    robot.joints.world_settled = true;
    robot.joints.leg_angles_rad = {"waist.pitch": -.2252874669, "waist.yaw": 0};
    controller.setTaskPath(id, [[...dock, 0]], "Set down", {yaw: Math.PI / 2, toleranceM: .008});
    robot.task!.holding = true;
    cell["docks"].set(id, dock);
    let frame = controller.snapshot();
    cadFleet.sync(frame.robots, id, null, false);
    const prior = cadFleet.saveWorkGrip(id)!;
    const left = [1.58594864746, -.08303216757, -.17470917381, .03, .57542500232, -.56402844759,
      .57247993966, -.77315673828, -.88913024902, -.9, -1.035, -.9, -1.035, -.9, -1.035,
      -.61322753906, -.54271850586, -.65126220703];
    expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 1, activeMask: 2, angles: [prior.angles[0]!, left],
      waistPitch: -.22620483246, waistYaw: 0, carryAttitude: [-.092970671,.144781772,-.410972434,.895263286]})).toBe(true);
    batch.assignments.set(id, {id: "board", worker: id, station: "board", phase: "deliver", progress: 0});
    lot.at = "sink"; lot.holder = id;
    localProps.update(batch);
    localProps.accept("produce", {p: [1.69185394156, 13.92891682467 + shiftY, .9804938511],
      q: [.021340748159,.020156956125,.722365327696,.690888270946]});
    const hand = new Vector3();
    expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
    cell["carryLocal"].set(id, cadFleet.visuals.get(id)!.container.worldToLocal(hand));
    cell["withdrawals"].set(id, {job: "board", source: "sink", stance: [2.23646, 18.24979],
      yaw: Math.PI / 2, steps: [], index: 0, cleared: true,
      loadUpInWrist: new Vector3(-.762145127785, .645630842643, .047912620691)});
    contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map([[id, "produce"]]), dt, []);
    expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
    let carried = 0, supported = false, opening = false, departed = false, backstepS = 0;
    try {
      const maxTicks = scenario === "drift-within-dock-off" ? hz * 14 : hz * 5;
      for (let tick = 0; tick < maxTicks; tick++) {
        cell.beforeStep(dt, frame);
        if (batch.completed.has("board")) {
          const release = cell["releasing"].get(id);
          if (release?.target && !release.exit) {
            expect(robot.goal_pos_m).toEqual([...dock, 0]);
            opening = true;
          }
          if (release?.exit && !departed) {
            expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
            expect(cadFleet.workContactReached(id, hand, .055)).toBe(true);
            departed = true;
          }
          if (release?.exit) {
            backstepS += dt;
            robot.joints.world_root = [0, 0, .9673 - .10 * Math.min(1, backstepS / .4)];
          }
          frame = controller.step(dt, idleCamera);
        } else {
          const rise = Math.max(0, Math.min(1, (tick * dt - .4) / .85));
          robot.joints.world_root = [-.03194525068 * (1 - rise), -.04211100968 * (1 - rise),
            .867653934026 + (.9673 - .867653934026) * rise];
          // Simulate the live Chromium lean shift once standing: 8.563 mm stays inside control.rs's 20 mm dock_off band,
          // while 25 mm exceeds dock_off and must stop lowering until feet re-dock inside 8 mm.
          if (scenario !== "never-entered-8mm" && tick * dt >= 1.5) {
            const targetY = dock[1] + (scenario === "drift-within-dock-off" ? -.008563 : -.025);
            const blend = Math.min(1, (tick * dt - 1.5) / .5);
            robot.pose.t[1] = baseY + (targetY - baseY) * blend;
          }
          const next = controller.snapshot();
          cell["accept"](frame, next);
          frame = next;
        }
        cell.afterStep(frame);
        const move = contacts.last!.agents.get(id)!;
        if (!batch.completed.has("board")) expect(move.carried.produce).toBeDefined();
        if (move.carried.produce) {
          carried++;
          expect(contacts.grasp.opposedPinch(id, "produce", cadFleet)).toBe(true);
          if (cell["ready"].get(id)) {
            expect(contacts.supportsPlacement("produce", id, stations.board.fixture, .0001)).toBe(true);
            supported = true;
          }
        }
        if (batch.completed.has("board") && !cell["releasing"].has(id)) break;
      }
      if (scenario === "drift-within-dock-off") {
        expect(carried).toBeGreaterThan(hz);
        expect(supported).toBe(true);
        expect(opening).toBe(true);
        expect(departed).toBe(true);
        expect(batch.completed.has("board")).toBe(true);
        expect(lot).toMatchObject({at: "board", holder: null, kg});
        expect(contacts.supportsResting("produce", stations.board.fixture)).toBe(true);
      } else {
        expect(batch.completed.has("board")).toBe(false);
        expect(supported).toBe(false);
      }
    } finally {
      cell.dispose();
    }
  }, 90_000);
}

test.each([30, 32])("Optimus lifts the loaded produce tray off the cooler shelf before turning at %i Hz", async hz => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell(true);
  const batch = new KitchenMealService(stations, lab, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
  controller.robots = [robot];
  // Accepted encoders and pan load from browser tick 456, while both pads held the bar on the shelf.
  const yaw = -3.141088076988309, dock: Vec3 = [5.302859947022214, 2.917043680869953, 0];
  robot.pose = {t: dock, q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  Object.assign(robot.joints, {mech_clock_s: 5.089156307, gait_phase: 31.976112133, gait_blend: 0, impact_brace: 0,
    waist_yaw_rad: 0, leg_angles_rad: {
      "left.hip.yaw": .044998942, "left.hip.roll": -.036389772, "left.hip.pitch": .209773628,
      "left.knee": -.625333412, "left.ankle.pitch": .415566984, "left.ankle.roll": .036389679,
      "right.hip.yaw": -.006990853, "right.hip.roll": -.039571396, "right.hip.pitch": .365579286,
      "right.knee": -.653758236, "right.ankle.pitch": .288185078, "right.ankle.roll": .039571355,
    }});
  controller.setPayload(id, 2.21738690367, [.598686682, .124708949, 1.015955636]);
  controller.setTaskPath(id, [dock], "Collect produce", {yaw: -Math.PI, toleranceM: .008});
  robot.task!.holding = true;
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const grip = cadFleet.saveWorkGrip(id)!;
  const left = [0.873884746, -0.09141599071, -0.04052402813, 0.6258053968, 0.5116482422, -0.6750456469, 0.5710855748,
    -0.7375839488, -0.8482215411, -0.9, -1.035, -0.9, -1.035, -0.9, -1.035, -0.6132275391, -0.5427185059, -0.651262207];
  expect(cadFleet.restoreWorkGrip(id, {...grip, hand: 1, activeMask: 2, waistPitch: -.034999997,
    angles: [grip.angles[0]!, left], carryAttitude: [-.146311106, .145033437, -.421206362, .883257359]})).toBe(true);
  batch.lots.produce.holder = id;
  batch.assignments.set(id, {id: "produce", worker: id, phase: "deliver", station: "sink", progress: 0});
  localProps.update(batch);
  const pan = localProps.cargo.get("produce")!, start = pan.getWorldPosition(new Vector3()), at = new Vector3();
  let rise = 0, acceptedGrips = 0;
  for (let i = 0; i < 5 * hz; i++) {
    cell.beforeStep(1 / hz, packet);
    packet = controller.step(1 / hz, idleCamera);
    cell.afterStep(packet);
    if (contacts.grasp.opposedPinch(id, "produce", cadFleet)) acceptedGrips++;
    expect(packet.robots[0]!.payload?.mass_kg).toBeCloseTo(2.21738690367, 8);
    rise = Math.max(rise, pan.getWorldPosition(at).y - start.y);
    if (rise < .045) expect(packet.robots[0]!.pose_blender_m.yaw).toBeCloseTo(yaw, 6);
  }
  expect(acceptedGrips).toBe(5 * hz);
  expect(rise).toBeGreaterThan(.065);
  expect(Math.hypot(at.x - start.x, at.z - start.z)).toBeGreaterThan(3);
  const turned = packet.robots[0]!.pose_blender_m.yaw - yaw;
  expect(Math.abs(Math.atan2(Math.sin(turned), Math.cos(turned)))).toBeGreaterThan(1.5);

  // Repeat the refused rotating first step on the actual tray and shelf, plus an inward control.
  const probe = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const shapes = visibleSolids(pan), shelf = contacts.world.fixtureSolids("vessel:cooler-shelf");
  // 31 prior solids + 3 physical solids from `carry cook grip left` and its 2 welded supports (frob-3kmgq).
  expect(shapes).toHaveLength(34);
  expect(shelf).toHaveLength(5);
  probe.addFixture("shelf", shelf.map(s => ({shape: s.solid})));
  probe.registerAgent({id, kind: "robot", links: [{id: "tray", shapes}]});
  const from: RigidPose = {p: [4.705999999534, 2.773499999965, .974], q: [0, 0, 1, -1.02552e-10]};
  const to: RigidPose = {p: [4.701732073600, 2.777623955396, .980499169862],
    q: [.009416802984, -.015752160588, .999640938978, -.019523994921]};
  const sweep = (end: RigidPose) => {
    probe.setAgentPose(id, from, {tray: from});
    const motion = {from, to: end};
    return probe.resolve([{id, root: motion, links: {tray: motion}}]).agents.get(id)!;
  };
  for (const inward of [to, {...from, p: [from.p[0], from.p[1], from.p[2] - .001] as Vec3}]) {
    const held = sweep(inward);
    expect(held.fraction).toBe(0);
    expect(held.contacts[0]).toMatchObject({a: {link: "tray", shape: 0}, b: {fixture: "shelf", shape: 0}, toi: 0});
  }
  expect(sweep({p: to.p, q: from.q}).fraction).toBe(1);
  cell.dispose();
}, 45_000);

function finishRecordedDrain(batch: KitchenMealService) {
  for (const job of ["base", "water", "produce", "beans", "dry", "board-setup", "wash", "board", "soup-water",
    "knife", "load-veg", "pasta-in", "drain"] as const) batch.completed.add(job);
  // The storage-start drain left this measured mass of pasta, retained water and oil in the hotel.
  const drain = {sourceWaterKg: 5.620823252, retainedWaterKg: 1.027670213, freeWaterInBasketKg: 0,
    drainedWaterKg: 4.593153039, runoffKg: 3.513761137, basketFoodKg: 0, pastaInPanKg: 1.736408291,
    oilInPanKg: .054, pastaSpilledKg: 0, oilSpilledKg: 0, spilledKg: 0, complete: true};
  batch["drained"] = drain;
  batch.pastaHotel.add(drain.pastaInPanKg - drain.retainedWaterKg + drain.oilInPanKg, drain.retainedWaterKg, 87);
  batch.lots["pasta-pan"].kg = batch.pastaHotel.contentsKg;
}

test("a docked empty arm gives up the cooler only after its shoulder has physically stopped the pickup", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell(true);
  const batch = new KitchenMealService(stations, lab, "hybrid", "soup-and-broccoli");
  cell.start("hybrid", "soup-and-broccoli", batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
  const dock: [number, number] = [5.294369562, 2.469496692], yaw = -3.140687721;
  robot.pose = {t: [...dock, 0], q: [0, 0, Math.sin(yaw/2), Math.cos(yaw/2)]};
  robot.yaw_rad = yaw;
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const job = {id: "lemon-wash", worker: id, phase: "collect", progress: 0, station: "cooler"} as const;
  batch.assignments.set(id, job);
  cell["docks"].set(id, dock);
  localProps.update(batch);
  cell["claimedTarget"].set(id, localProps.targetFor(batch, job, new Vector3()));
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map(), STEP_S, ["walkin_door"]);

  // First inward motor proposal from the raw 27-job shift at 3690.4 s. Replay the two
  // actual rigid CAD links, including the shape indices of the colliding surfaces.
  const waist = "waist.pitch", shoulder = "left.shoulder.roll";
  const links: AgentProposal["links"] = {
    [waist]: {
      from: {p:[5.294417914,2.475381634,1.066098343],q:[-.070819875,.703599608,.703567908,.070173610]},
      to: {p:[5.294409014,2.475379116,1.066099036],q:[-.077296790,.702908612,.702900513,.076652193]},
    },
    [shoulder]: {
      from: {p:[5.230131996,2.260366608,1.384666796],q:[-.090245778,.676715266,.725905911,.083503037]},
      to: {p:[5.224266135,2.260350654,1.383420226],q:[-.096169548,.665462457,.735145790,.086439595]},
    },
  };
  const replay = new SpatialContactWorld(), verts = makers.optimus!(false).links;
  replay.registerAgent({id,kind:"robot",links:[waist,shoulder].map(name =>
    ({id:name,shapes:bodyLinkShapes(verts.find(link=>link.name===name)!)}))});
  const root = planarPose(dock[0], dock[1], yaw);
  replay.setAgentPose(id, root, {[waist]:links[waist]!.from,[shoulder]:links[shoulder]!.from});
  const propose = () => replay.resolve([{id,root:{from:root,to:root},links}]);
  const first = propose().agents.get(id)!;
  expect(first.fraction).toBeGreaterThan(0);
  expect(first.fraction).toBeLessThan(1);
  for (const name of [waist,shoulder]) links[name]!.from = first.links[name]!;
  contacts.last = propose();
  const stopped = contacts.last.agents.get(id)!;
  expect(stopped.fraction).toBeLessThan(.02);
  expect(stopped.contacts).toContainEqual(expect.objectContaining({
    a:expect.objectContaining({agent:id,link:waist,shape:26}),
    b:expect.objectContaining({agent:id,link:shoulder,shape:0}),
  }));

  const members = cell["workers"](packet).filter(w=>w.id===id||w.id==="chef-line");
  const observe = (n: number, available = members) => {
    for (let i=0;i<n;i++) cell["clearBlockedPickups"](batch,available,packet,STEP_S);
  };
  controller.setTaskPath(id, [[dock[0]+1,dock[1],0]], "Cross the aisle");
  observe(241);
  expect(batch.pickupHandoffs).toHaveLength(0);
  controller.setTaskPath(id, [[...dock,0]], "Pick up the lemons", {yaw,toleranceM:.035});
  robot.task!.holding = true;
  expect(controller.isTaskDocked(id)).toBe(true);
  batch.lots["side-lemons"].holder = id;
  observe(241);
  expect(batch.pickupHandoffs).toHaveLength(0);
  batch.lots["side-lemons"].holder = null;
  observe(150);
  expect(batch.pickupHandoffs).toHaveLength(0);
  observe(100, members.filter(w=>w.id===id));
  expect(batch.pickupHandoffs).toHaveLength(0);
  observe(1);
  expect(batch.pickupHandoffs).toEqual([expect.objectContaining({
    job:"lemon-wash",worker:id,fixture:"self:waist.pitch/26:left.shoulder.roll/0",
  })]);
  expect(batch.lots["side-lemons"].holder).toBeNull();
  const release = cell["releasing"].get(id)!;
  expect(release).toMatchObject({blockedByOwnArm:true,unheld:true,clearOfStation:false});
  const worker = members.find(w=>w.id===id)!, wrist = new Vector3(), attitude = new Quaternion();
  expect(cadFleet.readToolFrame(id, wrist, attitude)).toBe(true);
  const hold = wrist.clone();
  for (let i=0;i<100 && !cadFleet.workContactReached(id,wrist,.055);i++) {
    cadFleet.setWorkTarget(id, hold, .055, STEP_S);
    cadFleet.readToolFrame(id, wrist, attitude);
  }
  expect(cadFleet.workContactReached(id,wrist,.055)).toBe(true);
  expect(wrist.distanceTo(release.target!)).toBeGreaterThan(.03);
  contacts.resolve(cadFleet,packet,packet,[],()=>{},localProps.physical(batch),new Map(),STEP_S,["walkin_door"]);
  const world = contacts.world, caddy = world.committedPose("side-lemons")!.root;
  const handle = localProps.cargoGripWorld("side-lemons", new Vector3(), worker.role)!;
  const near: RigidPose = {q:caddy.q,p:[
    caddy.p[0]+wrist.x-handle.x,caddy.p[1]-wrist.z+handle.z,caddy.p[2]+wrist.y-handle.y,
  ]};
  // An open aperture by itself cannot clear a caddy still between the pads.
  world.detachVessel("side-lemons",near);
  const clearance = () => world.gapsBetween({agent:id},{agent:"side-lemons"},.055);
  expect(clearance().length).toBeGreaterThan(0);
  const priorTarget = release.target;
  release.target = wrist.clone();
  cell["releasingHandle"](worker);
  expect(release.exit).toBeUndefined();
  release.target = priorTarget;
  world.detachVessel("side-lemons",caddy);
  expect(clearance()).toHaveLength(0);
  cell["releasingHandle"](worker);
  expect(release.exit?.[0]).toBeGreaterThan(dock[0]+.25);
  expect(release.clearOfStation).toBe(false);
  cell.dispose();
});

test.each([30, 32])("an unheld bean tray clears the empty thumb at the waist limit at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, kg = batch.lots.beans.kg;
  controller.robots = [robot];
  // Tick 7050 after passing the pantry pickup. At maximum torso
  // extension the middle finger still sits 21 mm from the cook knob.
  robot.pose.t = [11.109822346213, 1.930826857217, 0];
  robot.pose.q = [-.000429600108, .000421811257, .707101879858, .70711142617];
  robot.roll_rad = -.000011023224; robot.pitch_rad = -.001204077497; robot.yaw_rad = 1.570782832904;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [-.000023475577, .004653541475, .964139620192];
  robot.joints.leg_angles_rad = {"waist.yaw": -.000184049702};
  const frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const right = [.73252431625, .121247129001, 1.296303847765, .662833198422, -.600845583145, -.841234489394,
    -.54048096432, .773156738281, .889130249023, .773156738281, .889130249023, .773156738281, .889130249023,
    .773156738281, .889130249023, .613227539062, .542718505859, .651262207031];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 0, activeMask: 1, angles:[right, prior.angles[1]!],
    waistPitch: .08, waistYaw: 0, carryAttitude: [-.433791764524,.111458886987,-.415654883221,.791601313539]})).toBe(true);
  localProps.update(batch);
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map(), 1 / hz, []);
  cell["stepSeconds"] = 1 / hz;
  cell["releasing"].set(id, {job:"beans", station:"pantry", object:"beans", unheld:true, blockedOnVessel:true,
    blockedByOwnArm:true, liftingOffTray:true, stance:[11.109982989631,1.931065781363], yaw:1.570796849151,
    waistPitch:.08, target:new Vector3(11.060893439678,.9419723237,-2.337247071933)});
  const worker = cell["workers"](frame).find(w => w.id === id)!;
  const tray = contacts.world.committedPose("beans")!.root;
  const near = () => contacts.world.gapsBetween({agent:id}, {agent:"beans"}, .055);
  const first = near().sort((a,b) => a.gap_m-b.gap_m)[0]!;
  expect(first.a.link).toBe("right.hand.middle.pip");
  expect(first.b.shape).toBe(42);
  expect(first.gap_m).toBeCloseTo(.02110, 4);
  for (let tick = 0; tick < hz; tick++) {
    cell["accept"](frame, frame);
    expect(Math.abs(cadFleet.saveWorkGrip(id)!.waistPitch! - .08)).toBeLessThanOrEqual(Number.EPSILON);
    expect(near().every(c => c.gap_m >= 0)).toBe(true);
    expect(contacts.world.hasCarriedVessel(id)).toBe(false);
    cell["releasingHandle"](worker);
    if (cell["releasing"].get(id)?.exit) break;
  }
  expect(cell["releasing"].get(id)?.exit).toBeDefined();
  expect(near()).toHaveLength(0);
  expect(contacts.world.committedPose("beans")!.root).toEqual(tray);
  expect(batch.lots.beans).toMatchObject({at:"pantry",holder:null,kg});
  cell.dispose();
}, 60_000);

test("an Optimus pickup cannot use the cook knob or pass its index through the bean tray", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot;
  controller.robots = [robot];
  // Reconstruct the accepted index and wrist overlap at tick 7079.
  robot.pose.t = [11.10942273, 1.930609892, 0];
  robot.pose.q = [.000000156961, -.000000666501, .707106916084, .707106646289];
  robot.roll_rad = -.000000720598; robot.pitch_rad = .000001164551; robot.yaw_rad = 1.570796708342;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.000000248247, -.000000129294, .967123023287];
  robot.joints.leg_angles_rad = {"waist.yaw": .000000004605};
  const frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const right = [.669834063199, .097402444157, 1.649001456844, .175990798017, -.72019628333, -.369128821839,
    -.428556513551, .773156738281, .889130249023, .773156738281, .889130249023, .773156738281, .889130249023,
    .773156738281, .889130249023, .613227539062, .542718505859, .651262207031];
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 0, activeMask: 1, angles:[right, prior.angles[1]!],
    waistPitch: -.068667482994, waistYaw: 0})).toBe(true);
  localProps.update(batch);
  const intent = new Map([[id, "beans"]]);
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), intent, 1 / 32, []);
  const robotBar = contacts.grasp.handleOf("beans", "optimus"), knob = contacts.grasp.handleOf("beans", "staff");
  const gaps = contacts.world.gapsBetween({agent:id}, {agent:"beans"}, 0);
  const index = gaps.find(c => c.a.link === "right.hand.index.pip" && c.a.shape === 2 && c.b.shape === 11);
  expect(index?.gap_m).toBeCloseTo(-.002434, 5);
  expect(contacts.grasp.opposedPinch(id, "beans", cadFleet)).toBe(false);
  // A previously reached tool target cannot substitute for opposing pads.
  const pickup = {id:"beans", worker:id, phase:"collect", station:"pantry", progress:0} as const;
  batch.assignments.set(id, pickup);
  cell["ready"].set(id, true);
  const worker = cell["workers"](frame).find(w => w.id === id)!;
  expect(worker.handReady!(pickup)).toBe(false);
  expect(batch.lots.beans).toMatchObject({at:"pantry",holder:null});
  expect(robotBar.length).toBeGreaterThan(0);
  expect(knob.length).toBeGreaterThan(0);
  expect(robotBar.some(i => knob.includes(i))).toBe(false);
  expect(contacts.grasp.refusedDepth(id, "beans", cadFleet)).toBeLessThan(0);
  expect(contacts.grasp.faults().some(f => f.prop === "beans" && f.worker === id)).toBe(true);
  cell.dispose();
}, 60_000);

test.each([30, 32])("the empty bean hand sweeps stance corrections after the pickup passes at %i Hz", async hz => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, kg = batch.lots.beans.kg;
  controller.robots = [robot];
  // Delayed world, ticks 7392 and 7400. The arm stays still during
  // withdrawal, but the measured pelvis rolls the thumb through the tray.
  robot.pose.t = [11.109902, 1.930391856, 0];
  robot.pose.q = [.000533584494, -.000790003273, .707498970958, .706713730782];
  robot.roll_rad = -.000363670037; robot.pitch_rad = .001871634497; robot.yaw_rad = 1.571906484335;
  robot.joints.physics = "frankensim-world";
  robot.joints.world_root = [.012920882998, -.019349195009, .869317500103];
  robot.joints.leg_angles_rad = {"waist.yaw": .000004201241};
  const frame = controller.snapshot();
  cadFleet.sync(frame.robots, id, null, false);
  const prior = cadFleet.saveWorkGrip(id)!;
  const right = [.59393668124, -.519172229992, 1.27906536137, 1.25055880684, -.51008577246, -.857917822506,
    -.525140622835, .773156738281, .889130249023, .773156738281, .889130249023, .773156738281, .889130249023,
    .773156738281, .889130249023, .613227539062, .542718505859, .651262207031];
  const waistPitch = -.068667482994;
  expect(cadFleet.restoreWorkGrip(id, {...prior, hand: 0, activeMask: 1,
    angles: [right, prior.angles[1]!], waistPitch, waistYaw: 0})).toBe(true);
  localProps.update(batch);
  contacts.resolve(cadFleet, frame, frame, [], () => {}, localProps.physical(batch), new Map(), 1 / hz, []);
  const thumb = {agent: id, link: "right.hand.thumb.mcp", shape: 1}, beans = {agent: "beans"};
  const gap = () => contacts.world.gapsBetween(thumb, beans, .10).sort((a,b) => a.gap_m-b.gap_m)[0]?.gap_m;
  expect(gap()).toBeCloseTo(.021699, 4);
  const parked = contacts.world.committedPose("beans")!.root;
  cell["stepSeconds"] = 1 / hz;
  cell["releasing"].set(id, {job:"beans", station:"pantry", object:"beans", unheld:true, blockedOnVessel:true,
    stance:[11.10942273,1.93060989], yaw:1.570796708, waistPitch, exit:[11.10942291,1.47060989],
    target:new Vector3(11.26539263,.94960163,-2.27250084)});
  robot.pose.t = [11.109325069, 1.914424347, 0];
  robot.pose.q = [.000256027624, -.001077048248, .706964750645, .707247916761];
  robot.roll_rad = -.001160720546; robot.pitch_rad = .001885487658; robot.yaw_rad = 1.570394774922;
  robot.joints.world_root = [-.024173823205, -.018340002467, .867884307583];
  const correction = controller.snapshot();
  cell["accept"](correction, correction);
  expect(gap()).toBeGreaterThanOrEqual(0);
  expect(contacts.last!.agents.get(id)!.fraction).toBeLessThan(1);
  expect(contacts.last!.contacts.some(c => c.a.link === thumb.link && c.b.fixture === "vessel:beans")).toBe(true);
  // At tick 7448 the body has shifted back to the aisle side of the
  // knob. The rejected correction must not leave the hand locked there.
  robot.pose.t = [11.108213150444, 1.773829232407, 0];
  robot.pose.q = [.001594725946, -.001041078125, .706636478434, .707574208371];
  robot.roll_rad = .000785446418; robot.pitch_rad = .003727072892; robot.yaw_rad = 1.569471637608;
  robot.joints.world_root = [.022265490727, -.035742158235, .866974276151];
  const away = controller.snapshot();
  cell["accept"](away, away);
  expect(contacts.last!.agents.get(id)!.fraction).toBe(1);
  expect(contacts.world.gapsBetween({agent:id}, beans, .055)).toHaveLength(0);
  expect(contacts.world.committedPose("beans")!.root).toEqual(parked);
  expect(contacts.world.hasCarriedVessel(id)).toBe(false);
  expect(batch.lots.beans).toMatchObject({at:"pantry",holder:null,kg});
  cell.dispose();
}, 60_000);

test("alternating pantry carton and shoulder strikes withdraw only an empty robot at its final reach", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  cell.start("hybrid", "minestrone", batch);
  const id = cell.addStandbyRobot("optimus"), robot = controller.robots.find(r => r.id === id)!;
  expect(cell["waiting"].get(id)).toEqual([robot.pose.t[0],robot.pose.t[1]]);
  const pos: [number, number] = [11.0967113672, 1.8875648305], yaw = 1.5537753438;
  const dock: [number, number] = [11.1095, 1.9309999940];
  robot.pose = {t:[...pos,0],q:[0,0,Math.sin(yaw/2),Math.cos(yaw/2)]};
  robot.yaw_rad = yaw;
  const job = {id:"beans",worker:id,phase:"collect",progress:0,station:"pantry"} as const;
  batch.assignments.set(id, job);
  cell["docks"].set(id, dock);
  controller.setTaskPath(id, [[...dock,0]], "Pick up pantry beans", {yaw,toleranceM:.035});
  const packet = controller.snapshot();
  const r = packet.robots.find(r => r.id === id)!;
  cadFleet.sync(packet.robots, id, null, false);
  localProps.update(batch);
  contacts.resolve(cadFleet,packet,packet,[],()=>{},localProps.physical(batch),new Map(),STEP_S,[]);
  const wrist = new Vector3();
  expect(cadFleet.readToolFrame(id,wrist,new Quaternion())).toBe(true);
  cell["claimedTarget"].set(id, wrist.clone().add(new Vector3(0,0,-.134)));
  expect(controller.isTaskDocked(id)).toBe(false);
  const carton = "vessel:dry-pasta", finger = "left.hand.little.pip", shoulder = "left.shoulder.roll", waist = "waist.pitch";
  const body = makers.optimus!(false).links, root = planarPose(...pos,yaw);
  const replay = (links: AgentProposal["links"], shelf: boolean) => {
    const world = new SpatialContactWorld();
    if (shelf) world.addFixture(carton, contacts.world.fixtureSolids(carton).map(s => ({shape:s.solid,node:s.node})));
    world.registerAgent({id,kind:"robot",links:Object.keys(links).map(name =>
      ({id:name,shapes:bodyLinkShapes(body.find(l=>l.name===name)!)}))});
    world.setAgentPose(id,root,Object.fromEntries(Object.entries(links).map(([name,m])=>[name,m.from])));
    return world.resolve([{id,root:{from:root,to:root},links}]);
  };
  // Consecutive rigid-body proposals from t85.0333 and t85.0667 of the four-robot cold shift.
  const shelf = replay({[finger]:{
    from:{p:[10.9269916508,2.3181549694,.8896466409],q:[.3955727975,-.0052490548,.2521871260,.8831173551]},
    to:{p:[10.8860106836,2.3117562654,.8793514371],q:[.3932410773,.0302819764,.2660139574,.8795914003]},
  }},true);
  const self = replay({[shoulder]:{
    from:{p:[10.8754602288,1.9013841290,1.4004887926],q:[.6206534513,.2646947282,.6602722143,.3297978127]},
    to:{p:[10.8769366407,1.9043627296,1.4002700839],q:[.6016907804,.2519296077,.6651906913,.3633469716]},
  },[waist]:{
    from:{p:[11.0892282598,1.8898043580,1.0748829913],q:[.4837669899,.5179554139,.4915811497,.5060036185]},
    to:{p:[11.0906297918,1.8924646217,1.0746266099],q:[.4838868850,.5179459369,.4912168164,.5062524354]},
  }},false);
  expect(shelf.agents.get(id)!.fraction).toBeLessThan(.02);
  expect(shelf.contacts[0]!.b).toMatchObject({fixture:carton,shape:10});
  expect(self.agents.get(id)!.fraction).toBeLessThan(.02);
  expect(self.contacts[0]!.a).toMatchObject({agent:id,link:shoulder});
  expect(self.contacts[0]!.b).toMatchObject({agent:id,link:waist,shape:28});
  const members = cell["workers"](packet).filter(w=>w.id===id || w.id==="chef-prep");
  const observe = (count:number) => {
    for(let i=0;i<count;i++) {
      contacts.last = i%2 ? self : shelf;
      cell["clearBlockedPickups"](batch,members,packet,STEP_S);
    }
  };
  const stage = {key:"beans/collect/pantry/",step:1};
  cell["handStages"].set(id,stage);
  observe(242);
  expect(batch.pickupHandoffs).toHaveLength(0);
  stage.step = 2;
  r.velocity.speed_mps = .10;
  observe(242);
  expect(batch.pickupHandoffs).toHaveLength(0);
  r.velocity.speed_mps = 0;
  batch.lots.produce.holder = id;
  observe(242);
  expect(batch.pickupHandoffs).toHaveLength(0);
  batch.lots.produce.holder = null;
  observe(222);
  expect(batch.pickupHandoffs).toHaveLength(0);
  observe(22);
  expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job:"beans",worker:id,fixture:"self:left.shoulder.roll/0:waist.pitch/28"})]);
  expect(cell["releasing"].get(id)).toMatchObject({object:"beans",blockedByOwnArm:true,unheld:true});
  expect(batch.lots.beans).toMatchObject({at:"pantry",holder:null});
  // The dry-pasta trip was eligible first in the recipe and uses this same shelf.
  // When the retiring robot clears the pantry, the waiting cook takes the interrupted pickup.
  for (const done of ["board-setup","base","water","produce"] as const) batch.completed.add(done);
  batch["dispatch"](members, []);
  expect(batch.assignments.get("chef-prep")).toMatchObject({id:"beans",phase:"collect"});
  expect([...batch.assignments.values()].some(a=>a.id==="dry")).toBe(false);
  cell.dispose();
});

test("a stalled fingertip holds the pasta station only while the robot occupies its working area", async () => {
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  for (const atRange of [false, true]) {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
    cell.start("hybrid", "minestrone", batch);
    finishRecordedDrain(batch);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
    controller.robots = [robot];
    const {id} = robot, dock: [number, number] = [13.885539443, 8.633];
    const [x, y, yaw] = atRange ? [dock[0], dock[1], 0] as const
      : [9.923110651, 8.567371863, .490032890] as const;
    robot.pose = {t: [x, y, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
    robot.yaw_rad = yaw;
    const packet = controller.snapshot();
    cadFleet.sync(packet.robots, id, null, false);
    const pickup = {id: "pasta-pass", worker: id, station: "pasta", phase: "collect", progress: 0} as const;
    batch.assignments.set(id, pickup);
    cell["docks"].set(id, dock);
    localProps.update(batch);
    cell["claimedTarget"].set(id, localProps.targetFor(batch, pickup, new Vector3()));
    contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map(), STEP_S, []);
    const beforeProbe = contacts.last;
    const world = contacts.world, start = world.committedPose(id)!;
    const index = "right.hand.index.pip", finger = start.links[index]!;
    const skin = world.agentSolids(id).find(s => s.link === index && s.shape === 2)!.solid;
    const witness = solidGap(skin, finger, {kind: "sphere", c: [finger.p[0], finger.p[1] + 2, finger.p[2]], r: 0}, null);
    const forward = (point: Vec3, distance: number): Vec3 =>
      [point[0] - distance*witness.n[0], point[1] - distance*witness.n[1], point[2] - distance*witness.n[2]];
    // A fixed, millimetre-radius probe at the real fingertip's leading surface.
    // Translating the entire assembled robot preserves every inter-link distance.
    const probe = atRange ? "pickup-test-range-stop" : "pickup-test-aisle-stop";
    world.addFixture(probe, [{shape: {kind: "sphere", c: forward(witness.pa, .001 + .25*world.skin), r: .001}}]);
    const motion = (from: RigidPose) => ({from, to: {p: forward(from.p, .012), q: from.q}});
    contacts.last = world.resolve([{id, root: motion(start.root),
      links: Object.fromEntries(Object.entries(start.links).map(([link, pose]) => [link, motion(pose)]))}]);
    const blocked = contacts.last.agents.get(id)!;
    expect(blocked.fraction).toBeLessThan(.02);
    expect(blocked.contacts.some(c => c.a.link?.includes("hand") && c.b.fixture === probe)).toBe(true);
    const members = cell["workers"](packet).filter(w => w.id === id || w.id === "chef-prep");
    // A short stop cannot accumulate across a clear sweep. Even a sustained
    // obstruction must leave the pickup assigned if no other carrier is free.
    const strike = contacts.last;
    const alone = members.filter(w => w.id === id);
    for (const crew of [members, alone]) {
      contacts.last = strike;
      const ticks = crew === alone ? 241 : 120;
      for (let step = 0; step < ticks; step++) cell["clearBlockedPickups"](batch, crew, packet, STEP_S);
      expect(batch.pickupHandoffs).toHaveLength(0);
      expect(batch.assignments.get(id)).toBe(pickup);
      expect(cell["releasing"].has(id)).toBe(false);
      contacts.last = beforeProbe;
      cell["clearBlockedPickups"](batch, members, packet, STEP_S);
      expect(cell["blockedPickups"].has(id)).toBe(false);
    }
    contacts.last = strike;
    for (let step = 0; step < 241; step++) cell["clearBlockedPickups"](batch, members, packet, STEP_S);
    expect(batch.pickupHandoffs).toHaveLength(1);
    expect(members.find(w => w.id === id)?.available).toBe(false);
    expect(cell["releasing"].get(id)).toMatchObject({unheld: true, clearOfStation: !atRange, object: "pasta-pan"});
    cell.beforeStep(STEP_S, packet);
    expect([...batch.assignments.values()].some(a => a.id === "pasta-pass" && a.worker !== id)).toBe(!atRange);
    const cook = members.find(w => w.id === "chef-prep")!;
    const traffic = cell["traffic"]!;
    expect(traffic.plan(cook.id, cook.position, dock, stations.pasta.yaw).waitFor === id).toBe(atRange);
    if (!atRange) {
      const retreat = cell["releasing"].get(id)!.target!;
      expect(traffic.plan(cook.id, cook.position, [retreat.x,-retreat.z]).waitFor).toBe(id);
    }
    expect(batch.lots["pasta-pan"]).toMatchObject({at: "pasta", holder: null});
    expect(batch.lots["pasta-pan"].kg).toBeCloseTo(1.790408291, 8);
    expect(world.restingSupport("pasta-pan", null, "fx_" + stations.pasta.fixture.replaceAll("-", "_"), .00001, .99)).not.toBeNull();
  }
}, 30000);

test("a fingertip or the overhang of a carried load can occupy a dock while the chassis is clear", () => {
  const world = new SpatialContactWorld(), id = "carrier";
  world.registerAgent({id, kind: "robot", links: [
    {id: "chassis", shapes: [{kind: "box", c: [0, 0, 0], half: [.18, .25, .35]}]},
    {id: "finger", shapes: [{kind: "sphere", c: [0, 0, 0], r: .012}]},
  ]});
  const root = planarPose(1.3, 0, 0, .9), stand: [number, number] = [2.05, 0];
  const station = {fixture: "range", approach: stand, work: [2.7, 0, .9] as Vec3, yaw: 0};
  const fixture = {id: "range", min_m: [2.6, -.6, 0] as Vec3, max_m: [3.6, .6, .9] as Vec3};
  const still = (pose: RigidPose) => ({from: pose, to: pose});
  const clear = (fingerX: number, withLoad: boolean) => {
    const finger = planarPose(fingerX, 0, 0, .9);
    world.setAgentPose(id, root, {chassis: root, finger});
    const carried = withLoad ? {"long tray": {...still(planarPose(1.5, 0, 0, .9)),
      shapes: [{kind: "box" as const, c: [0, 0, 0] as Vec3, half: [.25, .10, .025] as Vec3}]}} : undefined;
    const accepted = world.resolve([{id, root: still(root), links: {chassis: still(root), finger: still(finger)}, carried}]).agents.get(id)!;
    return clearOfPickupStation(world, accepted, station, fixture, stand, {halfX: .34, halfY: .34}, .04);
  };
  expect(clear(1.56, false)).toBe(true);
  expect(clear(1.72, false)).toBe(false);
  expect(clear(1.56, true)).toBe(false);
});

test.each([30, 32])("Optimus lifts the pasta pan with both pads seated through delayed world withdrawal at %i Hz",
  hz => checkPastaLift(hz, 1), 90_000);

test("Optimus keeps the planted pickup dock while lifting the pasta pan with three ticks of wet-floor delay",
  () => checkPastaLift(30, 3), 90_000);

async function checkPastaLift(hz: number, delay: 1 | 3) {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  const {id} = robot, dt = 1 / hz;
  controller.robots = [robot];
  // Start empty on the turning apron. The workcell owns the approach,
  // hand closure, full hotel lift and first loaded stride.
  // The shorter approach settles 6.54 mm off centre, in the same 6–8 mm
  // interval as the 7.34 mm miss in the complete wet D3 service.
  robot.pose = {t: [delay === 3 ? 13.68554 : 13.23554, 8.633, 0], q: [0, 0, 0, 1]};
  robot.yaw_rad = 0;
  const world = new WorldFleet(bindings, worldRobotModels(), fixtures,
    delay === 3 ? {floorZones: parseFloorZones("shift")} : {});
  controller.useWorldPhysics(new DelayedWorldPhysics(world, delay));
  controller.armPosture = who => cadFleet.workArmAngles(who);
  try {
    finishRecordedDrain(batch);
    batch.completed.add("return-veg-tray");
    batch.assignments.set(id, {id: "pasta-pass", worker: id, station: "pasta", phase: "collect", progress: 0});
    localProps.update(batch);
    const hotel = localProps.cargo.get("pasta-pan")!, bounds = new Box3();
    const grate = controller.map.static_aabbs.find(b => b.id === stations.pasta.fixture)!;
    const range = "fx_" + stations.pasta.fixture.replaceAll("-", "_");
    let minGap = Infinity, maxTilt = 0, held = 0, moving = 0;
    const hand = new Vector3(), wrist = new Quaternion(), relative = new Quaternion();
    let pickup: Quaternion | undefined;
    let supported = false, clipped = false, start: Vec3 | undefined, dockX = 0, dockY = 0;
    let firstStepGap: number | undefined, keptDock = false;
    let packet = controller.snapshot();
    cadFleet.sync(packet.robots, id, null, false);
    for (let i = 0; i < 28 * hz; i++) {
      const priorGoal = robot.goal_pos_m, [x, y] = robot.pose.t;
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const step = contacts.last!.agents.get(id)!;
      const load = step.carried["pasta-pan"];
      if (!load) {
        expect(held).toBe(0);
        supported ||= contacts.supportsResting("pasta-pan", stations.pasta.fixture);
        continue;
      }
      const {p, q} = load;
      if (!start) {
        expect(supported).toBe(true);
        start = p;
        dockX = robot.pose.t[0];
        dockY = robot.pose.t[1];
        if (delay === 3) {
          const error = Math.hypot(x - priorGoal[0], y - priorGoal[1]);
          expect(error).toBeGreaterThan(.006);
          expect(error).toBeLessThanOrEqual(.008);
          keptDock = robot.goal_pos_m[0] === priorGoal[0] && robot.goal_pos_m[1] === priorGoal[1];
        }
      }
      expect(batch.lots["pasta-pan"].holder).toBe(id);
      expect(batch.lots["pasta-pan"].kg).toBeCloseTo(1.790408291, 8);
      expect(contacts.grasp.opposedPinch(id, "pasta-pan", cadFleet)).toBe(true);
      expect(cadFleet.readToolFrame(id, hand, wrist)).toBe(true);
      relative.set(q[0], q[2], -q[1], q[3]).premultiply(wrist.invert());
      pickup ??= relative.clone();
      expect(relative.angleTo(pickup)).toBeLessThan(.035);
      // The forearm clips the wrist on the way up. The next frame must
      // keep the very same bar between the two pads after the refit.
      clipped ||= step.fraction > 0 && step.fraction < 1 && step.contacts.some(c =>
        c.a.agent === id && c.b.agent === id && !c.compliant);
      maxTilt = Math.max(maxTilt, 2 * Math.asin(Math.hypot(q[0], q[1])));
      const footTravel = Math.hypot(robot.pose.t[0] - dockX, robot.pose.t[1] - dockY);
      if (Math.max(footTravel, Math.hypot(p[0] - start[0], p[1] - start[1])) >= .015) {
        moving++;
        const gap = Math.min(.12, ...contacts.world.gapsBetween({agent: "pasta-pan"}, {fixture: range}, .12).map(c => c.gap_m));
        if (footTravel >= .015) firstStepGap ??= gap;
        minGap = Math.min(minGap, gap);
      }
      held++;
      if (cell["withdrawals"].get(id)?.cleared) break;
    }
    expect(clipped).toBe(true);
    expect(held).toBeGreaterThan(hz);
    expect(moving).toBeGreaterThan(hz);
    expect(minGap).toBeGreaterThan(.04);
    expect(firstStepGap).toBeGreaterThan(.04);
    if (delay === 3) expect(keptDock).toBe(true);
    expect(maxTilt).toBeLessThan(8 * Math.PI / 180);
    expect(cell["withdrawals"].get(id)?.cleared).toBe(true);
    expect(bounds.setFromObject(hotel, true).max.x).toBeLessThan(grate.min_m[0]);
    expect(batch.pickupHandoffs).toHaveLength(0);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}

// frob-kitchen-world-pasta-index-73ezn. Final accepted bases and stopped tool
// centres from complete102 and complete124 on 4b50fc70 + wrrqc. The old index
// hit bar 9 on the rigid knuckle (102) or compliant pad (124). Start the new
// reach empty at the same dock, without credit for any prior contact time.
const pastaDockStops = [
  {seed: 102, x: 13.883167328916285, y: 8.640428474613424, yaw: -4.2973933611837927e-7,
    hand: [14.378598502425755, .9943892066561598, -8.806839798109259],
    miss: .01674946133529047, delay: 1, labour: 1.4768583435163856, tare: .8399275207275092},
  {seed: 124, x: 13.88169530819004, y: 8.638447301553962, yaw: -3.63017938403263e-7,
    hand: [14.388559932006782, .993609723568814, -8.775685744441454],
    miss: .049416937639878554, delay: 0, labour: 1.0442641247285405, tare: 1.1206155688735016},
] as const;

for (const stop of pastaDockStops) test(`Optimus carries the drained pan from world dock ${stop.seed} to a supported pass`, async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await asset("world/fixture_twins.json").json();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
  const world = new WorldFleet(bindings, worldRobotModels(), fixtures);
  controller.useWorldPhysics(stop.delay ? new DelayedWorldPhysics(world, stop.delay) : world);
  controller.armPosture = worker => cadFleet.workArmAngles(worker);
  try {
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    batch.scaleLabour(stop.labour);
    localProps.tareScale = stop.tare;
    finishRecordedDrain(batch);
    // Isolate pickup, loaded travel and placement. The cold shifts supply traffic.
    for (const job of ["return-veg-tray", "broth", "beans-in", "probe", "soup-pass"] as const) batch.completed.add(job);
    const id = "optimus-01", cargo = "pasta-pan";
    batch.assignments.set(id, {id: "pasta-pass", worker: id, station: "pasta", phase: "collect", progress: 0});
    cell.start(batch.mode, batch.menu, batch);
    for (const peer of [...controller.robots]) if (peer.id !== id) controller.removeRobot(peer.id);
    const robot = controller.robots[0]!;
    robot.pose = {t: [stop.x, stop.y, 0], q: [0, 0, Math.sin(stop.yaw / 2), Math.cos(stop.yaw / 2)]};
    robot.yaw_rad = stop.yaw;
    const pan = localProps.cargo.get(cargo)!, lot = batch.lots[cargo];
    const bar = pan.getObjectByName("meal_grip");
    if (!bar) throw new Error("Missing the pasta pan's grip frame");
    const range = "fx_" + stations.pasta.fixture.replaceAll("-", "_");
    const at = new Vector3(), hand = new Vector3(), wrist = new Quaternion();
    const released = () => cell.snapshot()?.releases.every(r => r.object !== cargo);
    let packet = controller.snapshot(), held = 0, supported = false, rise = 0;
    let seated: Vector3 | undefined, pickup: Vec3 | undefined, firstGap: number | undefined;
    for (let tick = 0; tick < 120 * 30; tick++) {
      cell.beforeStep(STEP_S, packet);
      packet = controller.step(STEP_S, idleCamera);
      cell.afterStep(packet);
      pan.getWorldPosition(at);
      if (!lot.holder && !held) {
        expect(contacts.supportsResting(cargo, stations.pasta.fixture)).toBe(true);
        if (!seated) {
          seated = at.clone();
          const missed = new Vector3(...stop.hand).distanceTo(bar.getWorldPosition(hand));
          expect(missed).toBeCloseTo(stop.miss, 7);
          expect(missed).toBeGreaterThan(HANDLE_TOLERANCE_M);
        }
        continue;
      }
      if (!lot.holder) {
        expect(lot.at).toBe("pass");
        if (released()) break;
        continue;
      }
      if (!seated) throw new Error("Pan lifted before the range supported it");
      expect(lot.holder).toBe(id);
      const pads = contacts.grasp.pinchWitnesses(id, cargo, cadFleet, GRASP_SURFACE_TOLERANCE_M);
      expect(pads?.thumb.b.shape).toBe(9);
      expect(pads?.index.b.shape).toBe(9);
      if (!pickup) {
        pickup = [...robot.pose.t];
        expect(Math.hypot(pickup[0] - 13.885539443026424, pickup[1] - 8.633000000100596)).toBeLessThanOrEqual(.008);
        expect(cadFleet.readToolFrame(id, hand, wrist)).toBe(true);
        expect(hand.distanceTo(bar.getWorldPosition(new Vector3()))).toBeLessThanOrEqual(HANDLE_TOLERANCE_M);
      }
      held++;
      // Require support at the last held pose, even if the pan brushed the pass earlier.
      supported = contacts.supportsPlacement(cargo, id, stations.pass.fixture);
      const travel = Math.hypot(at.x - seated.x, at.z - seated.z);
      const stride = Math.hypot(robot.pose.t[0] - pickup[0], robot.pose.t[1] - pickup[1]);
      if (travel < .09) rise = Math.max(rise, at.y - seated.y);
      if (Math.max(stride, travel) >= .015) {
        const gap = Math.min(.12, ...contacts.world.gapsBetween({agent: cargo}, {fixture: range}, .12).map(c => c.gap_m));
        if (stride >= .015) firstGap ??= gap;
        expect(gap).toBeGreaterThan(.04);
      }
      expect(2 * Math.asin(Math.hypot(pan.quaternion.x, pan.quaternion.z))).toBeLessThan(8 * Math.PI / 180);
    }
    expect(held).toBeGreaterThan(30);
    expect(firstGap).toBeGreaterThan(.04);
    expect(rise).toBeGreaterThan(.04);
    expect(seated?.distanceTo(at)).toBeGreaterThan(8);
    expect(supported).toBe(true);
    expect(batch.pickupHandoffs).toHaveLength(0);
    expect(lot).toMatchObject({at: "pass", holder: null});
    expect(lot.kg).toBeCloseTo(1.790408291, 8);
    expect(batch.completed.has("pasta-pass")).toBe(true);
    expect(contacts.supportsResting(cargo, stations.pass.fixture)).toBe(true);
    expect(released()).toBe(true);
    expect(contacts.grasp.audit.get(id + "\u0000" + cargo)?.overlapTicks).toMatchObject({forbidden: 0, "past-give": 0});
    expect(controller.worldFall).toBeNull();
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 240_000);

async function pickUpSupportedPasta(parkBeansAtRange = false) {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  cell.start("hybrid", "minestrone", batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  controller.robots = [robot];
  // Resting chassis and working-hand encoders at t=1460.600 s of the mixed raw shift.
  robot.pose = {t: [13.877845583, 8.632750862, -.000015069], q: [.000009943, .000392560, .000021784, .999999923]};
  robot.roll_rad = .000019903; robot.pitch_rad = .000785119; robot.yaw_rad = .000043575;
  robot.joints.mech_clock_s = 110.442116765;
  robot.joints.gait_phase = 693.928285349;
  robot.joints.gait_blend = .010079376;
  robot.joints.leg_angles_rad = {
    "left.hip.yaw": .005407858, "left.hip.roll": .004239295, "left.hip.pitch": .266455604,
    "left.knee": -.650834195, "left.ankle.pitch": .384378576, "left.ankle.roll": -.004235049,
    "right.hip.yaw": -.000380567, "right.hip.roll": .005672102, "right.hip.pitch": .289835254,
    "right.knee": -.654422255, "right.ankle.pitch": .365892027, "right.ankle.roll": -.005672398,
  };
  controller.setTaskPath(robot.id, [[13.885539443, 8.633, 0]], "Collect pasta pan", {yaw: 0, toleranceM: .008});
  robot.task!.holding = true;
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, robot.id, null, false);
  const gait = cadFleet.saveWorkGrip(robot.id)!;
  const left = [-.208771949, .106055835, -.069065993, .241486489, .036946905, .196510103, -.101155066,
    -.301514215, -.346741347, -.346059436, -.397968351, -.346059436, -.397968351, -.346059436,
    -.397968351, -.462163086, -.317340088, -.380808105];
  expect(cadFleet.restoreWorkGrip(robot.id, {...gait, hand: 1, activeMask: 2, angles: [gait.angles[0]!, left],
    waistPitch: -.035274792})).toBe(true);
  finishRecordedDrain(batch);
  if (parkBeansAtRange) {
    // The previous cook left this carrier on the burner at 102.033 s of the raw shift.
    batch.lots.beans.at = "soup";
    localProps.accept("beans", {p: [14.560816212, 8.563001745, .914716185], q: [0, 0, 0, 1]});
  }
  const lot = batch.lots["pasta-pan"];
  batch.assignments.set(robot.id, {id: "pasta-pass", worker: robot.id, station: "pasta", phase: "collect", progress: 0});
  localProps.update(batch);
  const pan = localProps.cargo.get("pasta-pan")!, at = new Vector3();
  const seatedHeight = pan.getWorldPosition(at).y;
  let gripError: number | undefined, opposedFrames = 0, hipStops = 0, rangeSupported = false;
  for (let i = 0; i < 310 && !packet.robots[0]!.payload; i++) {
    cell.beforeStep(STEP_S, packet);
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    const step = contacts.last!.agents.get(robot.id)!;
    if (!lot.holder) rangeSupported ||= !!contacts.world.restingSupport("pasta-pan", null,
      "fx_" + stations.pasta.fixture.replaceAll("-", "_"), .00001, .99);
    if (step.fraction < .1 && step.contacts.some(c => c.a.link === "left.hip.pitch" && c.b.link === "left.hand.middle.pip")) hipStops++;
    if (contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)) {
      opposedFrames++;
      if (lot.holder === robot.id && gripError === undefined) {
        cadFleet.readToolFrame(robot.id, at, new Quaternion());
        gripError = at.distanceTo(pan.getObjectByName("meal_grip")!.getWorldPosition(new Vector3()));
      }
    }
  }
  expect(rangeSupported).toBe(true);
  expect(hipStops).toBe(0);
  expect(opposedFrames * STEP_S).toBeGreaterThanOrEqual(7);
  expect(lot.holder).toBe(robot.id);
  expect(batch.assignments.get(robot.id)?.phase).toBe("deliver");
  expect(gripError).toBeDefined();
  expect(gripError!).toBeLessThan(.002);
  expect(packet.robots[0]!.payload?.mass_kg).toBeCloseTo(lot.kg + .82, 7);
  expect(pan.getWorldPosition(at).y).toBeGreaterThan(seatedHeight + .003);
  return {cell, batch, controller, cadFleet, contacts, robot, pan, lot, packet, localProps};
}

test("the docked Optimus seizes the drained pasta hotel with opposing fingertips and takes its weight", async () => {
  const {cell} = await pickUpSupportedPasta();
  cell.dispose();
}, 65_000);

test("blocked Optimus hotel pickup recovers from rigid index PIP shell stop and seats pan on pass at 30 and 32 Hz (72v2s)", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const recordedDocked = {
    pose: {
      t: [13.881284210037666, 8.639447724043613, 2.180871468114196e-8] as Vec3,
      q: [0.000006653896347725106, -0.000006692757809442253, -4.4196841508425675e-7, 0.9999999999553688] as [number, number, number, number],
    },
    roll: 0.000013307798612416377, pitch: -0.000013385509737062762, yaw: -8.840258960418623e-7,
    mastPitch: 0.017427999999999985, mechClock: 120.51586585852557, gaitPhase: 757.2235176443127, gaitBlend: 0,
    holding: true,
    legs: {
      "left.hip.yaw": 0.8998940847718713, "left.hip.roll": 0.14400548346141087, "left.hip.pitch": 0.4217700645457322,
      "left.knee": -0.48052193479986177, "left.ankle.pitch": 0.05873666607430178, "left.ankle.roll": -0.14401093222684583,
      "right.hip.yaw": -0.02324971087929715, "right.hip.roll": -0.0673321511052607, "right.hip.pitch": 0.43771930207898624,
      "right.knee": -0.5832516604556653, "right.ankle.pitch": 0.14553303475934895, "right.ankle.roll": 0.06733246567128036,
    },
  };
  const recordedApproach = {
    pose: {
      t: [13.878558722796042, 8.643052580661752, -0.00002405820393939911] as Vec3,
      q: [-0.0002581331039434645, 0.00025891137089790014, -7.943252953232478e-7, 0.9999999331657836] as [number, number, number, number],
    },
    roll: -0.0005162666768517772, pitch: 0.0005178223202456905, yaw: -0.0000017223179070145127,
    mastPitch: 0.006711999999999996, mechClock: 120.50990373073684, gaitPhase: 757.1860564905909, gaitBlend: 0.01,
    holding: false,
    legs: {
      "left.hip.yaw": 0.9, "left.hip.roll": 0.145, "left.hip.pitch": 0.42269985785418634,
      "left.knee": -0.4864011288960488, "left.ankle.pitch": 0.06430877036294079, "left.ankle.roll": -0.1447897481511505,
      "right.hip.yaw": -0.023248241542832677, "right.hip.roll": -0.07217210599438856, "right.hip.pitch": 0.43888310203115294,
      "right.knee": -0.5799908904556653, "right.ankle.pitch": 0.1410962533266931, "right.ankle.roll": 0.07215992850676631,
    },
  };

  for (const [hz, rec, deliver] of [
    [30, recordedDocked, true],
    [32, recordedApproach, false],
  ] as const) {
    const dt = 1 / hz;
    const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
    cell.start("hybrid", "minestrone", batch);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
    controller.robots = [robot];
    robot.pose = {t: [...rec.pose.t], q: [...rec.pose.q]};
    robot.roll_rad = rec.roll; robot.pitch_rad = rec.pitch; robot.yaw_rad = rec.yaw;
    robot.joints.mech_clock_s = rec.mechClock;
    robot.joints.gait_phase = rec.gaitPhase;
    robot.joints.gait_blend = rec.gaitBlend;
    robot.joints.mast_pitch_rad = rec.mastPitch;
    robot.joints.leg_angles_rad = {...rec.legs};
    controller.setTaskPath(robot.id, [[13.885539443026424, 8.633000000100596, 0]], "Collect pasta pan", {yaw: 0, toleranceM: .008});
    if (rec.holding) robot.task!.holding = true;
    finishRecordedDrain(batch);
    batch.assignments.set(robot.id, {id: "pasta-pass", worker: robot.id, station: "pasta", phase: "collect", progress: 0});
    let packet = controller.snapshot();
    cadFleet.sync(packet.robots, robot.id, null, false);
    localProps.update(batch);
    const pan = localProps.cargo.get("pasta-pan")!, startY = pan.getWorldPosition(new Vector3()).y;
    const gripTarget = pan.getObjectByName("meal_grip")!.getWorldPosition(new Vector3());

    let sawHardStop = false, checkedNaiveRefusal = false, opposedS = 0;
    let compressedBoth = false, sameBarShape: number | undefined;
    const maxSteps = deliver ? Math.ceil(60 * hz) : Math.ceil(14 * hz);
    for (let i = 0; i < maxSteps; i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const step = contacts.last!.agents.get(robot.id)!;
      const rigidHit = step.fraction < 0.05 && step.contacts.find(c =>
        !c.compliant && c.a.agent === robot.id && c.a.link === "left.hand.index.pip" &&
        c.a.shape === 0 && c.b.fixture === "vessel:pasta-pan" && c.b.shape === 9);
      if (rigidHit) {
        sawHardStop = true;
        if (!checkedNaiveRefusal) {
          // Matched negative control: re-sending the unrolled closing command at this exact
          // blocked pose still stops on rigid left.hand.index.pip shape 0 vs handle shape 9.
          checkedNaiveRefusal = true;
          const saved = cadFleet.saveWorkGrip(robot.id)!;
          const savedLast = contacts.last;
          const naive = contacts.resolve(cadFleet, packet, packet, [], (_p, advance) => {
            cadFleet.sync(packet.robots, robot.id, null, false);
            if (advance) cadFleet.setWorkTarget(robot.id, gripTarget, 0.024, dt, undefined, {precision: "approach"});
            return true;
          }, localProps.physical(batch), new Map([[robot.id, "pasta-pan"]]), dt, []);
          const naiveStep = contacts.last!.agents.get(robot.id)!;
          expect(naive.get(robot.id)).toBeLessThan(0.02);
          expect(naiveStep.contacts.some(c =>
            !c.compliant && c.a.link === "left.hand.index.pip" && c.a.shape === 0 &&
            c.b.fixture === "vessel:pasta-pan" && c.b.shape === 9)).toBe(true);
          expect(contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)).toBe(false);
          cadFleet.restoreWorkGrip(robot.id, saved);
          contacts.last = savedLast;
        }
      }
      if (!batch.lots["pasta-pan"].holder && !batch.completed.has("pasta-pass")) {
        expect(contacts.supportsResting("pasta-pan", stations.pasta.fixture)).toBe(true);
      }
      if (contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)) {
        opposedS += dt;
        const pads = contacts.grasp.pinchWitnesses(robot.id, "pasta-pan", cadFleet, GRASP_SURFACE_TOLERANCE_M);
        if (pads && pads.index.gap_m < 0 && pads.thumb.gap_m < 0 && pads.index.b.shape === pads.thumb.b.shape) {
          compressedBoth = true;
          sameBarShape = pads.index.b.shape;
        }
      }
      if (deliver && batch.completed.has("pasta-pass")) break;
      if (!deliver && batch.assignments.get(robot.id)?.phase === "deliver" &&
          pan.getWorldPosition(new Vector3()).y > startY + 0.005) break;
    }
    expect(sawHardStop).toBe(true);
    expect(checkedNaiveRefusal).toBe(true);
    expect(compressedBoth).toBe(true);
    expect(sameBarShape).toBe(9);
    expect(opposedS).toBeGreaterThanOrEqual(7);
    expect(batch.pickupHandoffs).toHaveLength(0);
    if (deliver) {
      expect(batch.completed.has("pasta-pass")).toBe(true);
      expect(batch.lots["pasta-pan"]).toMatchObject({at: "pass", holder: null});
      expect(batch.lots["pasta-pan"].kg).toBeCloseTo(1.790408291, 7);
      expect(contacts.supportsResting("pasta-pan", stations.pass.fixture)).toBe(true);
    } else {
      expect(batch.lots["pasta-pan"].holder).toBe(robot.id);
      expect(batch.assignments.get(robot.id)?.phase).toBe("deliver");
      expect(pan.getWorldPosition(new Vector3()).y).toBeGreaterThan(startY + 0.005);
    }
    cell.dispose();
  }
}, 120_000);

test("externally obstructed and unrecoverable rigid-shell hotel pickups keep food supported and hand off distinctly to the cook (72v2s)", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const setupJammed = async (externalCollar: boolean) => {
    const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
    if (externalCollar) {
      contacts.world.addFixture("test-bar-collar", [{shape: {kind: "sphere", c: [14.374, 8.823, 0.976], r: 0.018}}]);
    }
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
    cell.start("hybrid", "minestrone", batch);
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
    controller.robots = [robot];
    robot.pose = {
      t: [13.881284210037666, 8.639447724043613, 2.180871468114196e-8],
      q: [0.000006653896347725106, -0.000006692757809442253, -4.4196841508425675e-7, 0.9999999999553688],
    };
    robot.roll_rad = 0.000013307798612416377; robot.pitch_rad = -0.000013385509737062762; robot.yaw_rad = -8.840258960418623e-7;
    robot.joints.mech_clock_s = 120.51586585852557;
    robot.joints.gait_phase = 757.2235176443127;
    robot.joints.gait_blend = 0;
    robot.joints.mast_pitch_rad = 0.017427999999999985;
    robot.joints.leg_angles_rad = {
      "left.hip.yaw": 0.8998940847718713, "left.hip.roll": 0.14400548346141087, "left.hip.pitch": 0.4217700645457322,
      "left.knee": -0.48052193479986177, "left.ankle.pitch": 0.05873666607430178, "left.ankle.roll": -0.14401093222684583,
      "right.hip.yaw": -0.02324971087929715, "right.hip.roll": -0.0673321511052607, "right.hip.pitch": 0.43771930207898624,
      "right.knee": -0.5832516604556653, "right.ankle.pitch": 0.14553303475934895, "right.ankle.roll": 0.06733246567128036,
    };
    controller.setTaskPath(robot.id, [[13.885539443026424, 8.633000000100596, 0]], "Collect pasta pan", {yaw: 0, toleranceM: .008});
    robot.task!.holding = true;
    finishRecordedDrain(batch);
    for (const done of ["return-veg-tray", "broth", "beans-in", "probe", "soup-pass"] as const) batch.completed.add(done);
    batch.assignments.set(robot.id, {id: "pasta-pass", worker: robot.id, station: "pasta", phase: "collect", progress: 0});
    const packet = controller.snapshot();
    cadFleet.sync(packet.robots, robot.id, null, false);
    localProps.update(batch);
    return {stations, controller, cadFleet, contacts, cell, batch, localProps, robot, packet};
  };

  // A: Deliberately obstructed external collar stops pickup, keeps hot pan supported, and reports the distinct external fixture.
  {
    const {stations, controller, cadFleet, contacts, cell, batch, localProps, robot, packet: p0} = await setupJammed(true);
    let packet = p0;
    const startY = localProps.cargo.get("pasta-pan")!.getWorldPosition(new Vector3()).y;
    for (let i = 0; i < 360 && batch.pickupHandoffs.length === 0; i++) {
      cell.beforeStep(STEP_S, packet);
      packet = controller.step(STEP_S, idleCamera);
      cell.afterStep(packet);
      expect(contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)).toBe(false);
    }
    expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job: "pasta-pass", worker: robot.id, fixture: "test-bar-collar"})]);
    expect(batch.lots["pasta-pan"]).toMatchObject({at: "pasta", holder: null});
    expect(batch.lots["pasta-pan"].kg).toBeCloseTo(1.790408291, 7);
    expect(localProps.cargo.get("pasta-pan")!.getWorldPosition(new Vector3()).y).toBeCloseTo(startY, 5);
    expect(contacts.supportsResting("pasta-pan", stations.pasta.fixture)).toBe(true);
    cell.dispose();
  }

  // B: Unrecoverable rigid-shell contact on vessel:pasta-pan hands off distinctly, withdraws Optimus, and the cook physically seats the pan on the pass.
  {
    const {stations, controller, cadFleet, contacts, cell, batch, robot, packet: p0} = await setupJammed(false);
    let packet = p0, cookPickedUp = false;
    for (let i = 0; i < 2400 && !batch.completed.has("pasta-pass"); i++) {
      const stage = cell["handStages"].get(robot.id);
      if (stage && stage.step >= 2) stage.shellRolls = 8;
      cell.beforeStep(STEP_S, packet);
      packet = controller.step(STEP_S, idleCamera);
      cell.afterStep(packet);
      if (!batch.pickupHandoffs.length) {
        expect(contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)).toBe(false);
        expect(batch.lots["pasta-pan"].holder).toBeNull();
        expect(contacts.supportsResting("pasta-pan", stations.pasta.fixture)).toBe(true);
      }
      if (batch.lots["pasta-pan"].holder === "chef-line") cookPickedUp = true;
    }
    expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job: "pasta-pass", worker: robot.id, fixture: "vessel:pasta-pan"})]);
    expect(cookPickedUp).toBe(true);
    expect(batch.completed.has("pasta-pass")).toBe(true);
    expect(batch.lots["pasta-pan"]).toMatchObject({at: "pass", holder: null});
    expect(batch.lots["pasta-pan"].kg).toBeCloseTo(1.790408291, 7);
    expect(contacts.supportsResting("pasta-pan", stations.pass.fixture)).toBe(true);
    cell.dispose();
  }
}, 120_000);

async function replayStockpotWithdrawal(grate: "recorded" | "seated") {
  const {cell, batch, controller, cadFleet, contacts, robot, pan, lot, localProps} = await pickUpSupportedPasta(true);
  const id = robot.id, cargo = "pasta-pan", table = "fx_preptable_prep_4";
  const hand = new Vector3(), wrist = new Quaternion();
  expect(cadFleet.readToolFrame(id, hand, wrist)).toBe(true);
  const handInPan = pan.worldToLocal(hand.clone());
  const wristInPan = pan.getWorldQuaternion(new Quaternion()).invert().multiply(wrist);
  const pickup = cadFleet.saveWorkGrip(id)!;
  // The 30 Hz browser stopped here at tick 41187. Use its legs, load and goal;
  // the working hand comes from the supported pickup above.
  const steel: RigidPose = {p: [14.416443927, 8.904032841, .968286777],
    q: [-.001464328966, -.004579644886, .017062381294, .999842866524]};
  const goal: Vec3 = [13.317661928, 8.815775906, 0];
  robot.pose = {t: [13.736143221, 8.675769808, -.000158157],
    q: [-.001131432415, .003078696811, -.000669277508, .999994396761]};
  robot.roll_rad = -.002267018; robot.pitch_rad = .006155884; robot.yaw_rad = -.001345540;
  robot.linear_vel_mps = [0, 0, 0]; robot.angular_vel_rps = [0, 0, 0];
  Object.assign(robot.joints, {mech_clock_s: 545.735421297, gait_phase: 3428.956780699,
    gait_blend: 1, waist_yaw_rad: -.001791832, mast_yaw_rad: .000508322, mast_pitch_rad: -.001470136,
    leg_angles_rad: {
      "left.hip.yaw": .000927761, "left.hip.roll": .034671613, "left.hip.pitch": .153883176,
      "left.knee": -.594061751, "left.ankle.pitch": .440178836, "left.ankle.roll": -.034671786,
      "right.hip.yaw": -.001300320, "right.hip.roll": -.057280859, "right.hip.pitch": .405398426,
      "right.knee": -.590374795, "right.ankle.pitch": .178033476, "right.ankle.roll": .057281018}});
  controller.tick = 41187; controller.sim_time_s = controller.tick * STEP_S;
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  localProps.accept(cargo, steel);
  const target = pan.localToWorld(handInPan), attitude = pan.getWorldQuaternion(new Quaternion()).multiply(wristInPan);
  for (let i = 0; i < 60; i++) {
    cadFleet.setWorkTarget(id, target, .024, STEP_S, pickup.waistPitch,
      {precision: "carry", attitude, positionToleranceM: 1e-7});
    cadFleet.readToolFrame(id, hand, wrist);
    if (hand.distanceTo(target) < 1e-7 && wrist.angleTo(attitude) < 1e-6) break;
  }
  expect(hand.distanceTo(target)).toBeLessThan(1e-5);
  expect(wrist.angleTo(attitude)).toBeLessThan(1e-4);
  expect(cadFleet.saveWorkGrip(id)!.angles[1]!.slice(7)).toEqual(pickup.angles[1]!.slice(7));
  // Tick 41187 predates both the grate fix and the open-loop stockpot handle
  // (whose 10 mm crossbar sits 15 mm below the former solid tab top at 0.233 m).
  // Replay the recorded obstacle at that handle height as well as the seated
  // open-loop pot with the same pan, legs, hand and command.
  const pot = localProps.physical(batch).find(p => p.id === "stockpot-pasta")!.mesh;
  expect(pot.position.y).toBeCloseTo(.914, 6);
  if (grate === "recorded") {
    pot.position.y = .918 + .015;
    pot.updateWorldMatrix(true, true);
  }
  contacts.reset();
  contacts.resolve(cadFleet, packet, packet, [], p => cadFleet.sync(p.robots, id, null, false),
    localProps.physical(batch), new Map([[id, cargo]]), STEP_S, []);
  expect(contacts.supportsResting("stockpot-pasta", "range-6b-2")).toBe(grate === "seated");
  const pinch = contacts.grasp.pinchWitnesses(id, cargo, cadFleet, GRASP_SURFACE_TOLERANCE_M)!;
  expect(pinch.index.gap_m).toBeLessThan(0); expect(pinch.thumb.gap_m).toBeLessThan(0);
  const stockpot = contacts.world.fixtureSolids("vessel:stockpot-pasta").find(s => s.shape === 280)!;
  const gap = solidGap(visibleSolids(pan)[2]!, steel, stockpot.solid, null).gap;
  if (grate === "recorded") {
    expect(gap).toBeGreaterThan(0);
    expect(gap).toBeLessThan(.001);
  } else {
    expect(gap).toBeGreaterThan(.010);
  }
  cell["carryLocal"].set(id, cadFleet.visuals.get(id)!.container.worldToLocal(hand.clone()));
  cell["withdrawals"].set(id, {job: "pasta-pass", source: "pasta", stance: [robot.pose.t[0], robot.pose.t[1]],
    yaw: 0, steps: [], index: 0, cleared: false, liftAttitude: wrist.clone(), exit: [goal[0], goal[1]]});
  controller.setTaskPath(id, [goal], "Clear the shelf", {yaw: 0, toleranceM: .025, faceDockOnApproach: true});
  const [startX, startY] = robot.pose.t;
  let refusedAtPot = false, steppedOff = false, clearedRange = false, landedWhileHeld = false;
  for (let i = 0; i < 1800 && lot.holder === id; i++) {
    cell.beforeStep(STEP_S, packet); packet = controller.step(STEP_S, idleCamera); cell.afterStep(packet);
    if (!clearedRange) {
      const motion = contacts.last!.agents.get(id)!;
      refusedAtPot ||= motion.fraction === 0 && motion.contacts.some(c => c.a.agent === cargo && c.a.shape === 2 &&
        c.b.fixture === "vessel:stockpot-pasta" && c.b.shape === stockpot.shape);
      steppedOff ||= refusedAtPot && Math.abs(robot.pose.t[0] - startX) < .025 && robot.pose.t[1] < startY - .025;
      clearedRange = (grate === "seated" || steppedOff) && robot.pose.t[0] < startX - .30;
      for (const fixture of ["vessel:stockpot-pasta", "vessel:beans"]) {
        const hits = contacts.world.gapsBetween({agent: cargo}, {fixture}, .002);
        expect(hits.every(c => c.gap_m >= -1e-8)).toBe(true);
      }
    }
    if (lot.holder === id) {
      expect(contacts.grasp.opposedPinch(id, cargo, cadFleet)).toBe(true);
      expect(packet.robots[0]!.payload?.mass_kg).toBeCloseTo(2.610408291, 7);
      landedWhileHeld ||= contacts.supportsPlacement(cargo, id, "preptable-prep-4");
    }
  }
  if (grate === "recorded") {
    expect(refusedAtPot).toBe(true);
    expect(steppedOff).toBe(true);
  } else {
    // With the base on the grate the same withdrawal clears the pot directly.
    expect(refusedAtPot).toBe(false);
  }
  expect(clearedRange).toBe(true);
  expect(landedWhileHeld).toBe(true); expect(lot.holder).toBeNull();
  expect(batch.completed.has("pasta-pass")).toBe(true); expect(lot.kg).toBeCloseTo(1.790408291, 7);
  expect(contacts.world.restingSupport(cargo, null, table, .002, .88)?.b.node).toBe(table);
  cell.dispose();
}

test("the loaded Optimus steps off the stockpot and sets its pasta on the steel pass",
  () => replayStockpotWithdrawal("recorded"), 90_000);

test("the loaded Optimus clears the seated stockpot with the recorded pan pose",
  () => replayStockpotWithdrawal("seated"), 90_000);

test("the recorded loaded shoulder clears its machined seat and stops when driven into the remaining ribs", () => {
  const id = "optimus-01", waist = "waist.pitch", shoulder = "left.shoulder.roll";
  const links = makers.optimus!().links, body = articulatedRobotDef(id, links);
  const waistLink = body.links.find(l => l.id === waist)!, shoulderLink = body.links.find(l => l.id === shoulder)!;
  const casing = links.find(l => l.name === waist)!;
  const housing = bodyLinkShapeIndices(casing, p => p.s === "optimus-chest").map(i => waistLink.shapes[i]!);
  const cover = shoulderLink.shapes[1]!;
  // Both transforms are the old motor proposal from the loaded route replay.
  const trunk = {
    from: {p: [6.899237729, 13.106845499, 1.079749147], q: [-.024955917, .703213631, .708859047, .048853286]},
    to: {p: [6.892979468, 13.107113802, 1.081097956], q: [-.024688878, .703201460, .708862031, .049120128]},
  } satisfies AgentProposal["root"];
  const arm = {
    from: {p: [6.858155547, 12.889957569, 1.400875105], q: [-.152084956, .762545269, .586706896, .226207642]},
    to: {p: [6.851734702, 12.890237324, 1.402210806], q: [-.152366166, .765453786, .581372403, .229937345]},
  } satisfies AgentProposal["root"];
  function closest(motion: AgentProposal["root"], t: number) {
    const torso = interpolatePose(trunk, t), shoulderPose = interpolatePose(motion, t);
    return housing.map(piece => solidGap(piece, torso, cover, shoulderPose))
      .reduce((a, b) => a.gap < b.gap ? a : b);
  }
  function sweep(motion: AgentProposal["root"]) {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id, kind: "robot", links: [
      {...waistLink, shapes: housing}, {...shoulderLink, shapes: [cover]},
    ]});
    return world.resolve([{id, root: trunk, links: {[waist]: trunk, [shoulder]: motion}}]).agents.get(id)!;
  }
  // The previous one-piece chest filled the drive seat and refused this motion.
  for (const t of [0, .5, 1]) expect(closest(arm, t).gap).toBeGreaterThan(.011);
  expect(sweep(arm).fraction).toBe(1);
  // Move the same casing cover another 25 mm into the closest surviving rib.
  const towardRib = closest(arm, 1).n, p = arm.to.p;
  const inward = {from: arm.from, to: {...arm.to, p: [
    p[0] + .025 * towardRib[0], p[1] + .025 * towardRib[1], p[2] + .025 * towardRib[2],
  ]}} satisfies AgentProposal["root"];
  expect(closest(inward, 1).gap).toBeLessThan(-.005);
  const result = sweep(inward);
  expect(result.fraction).toBeGreaterThan(0);
  expect(result.fraction).toBeLessThan(.6);
  expect(closest(inward, result.fraction).gap).toBeGreaterThanOrEqual(-1e-7);
  expect(result.contacts.some(c => c.a.link === waist && c.b.link === shoulder)).toBe(true);
});

async function checkRecordedPastaGrip() {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  cell.start("hybrid", "minestrone", batch);
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!;
  controller.robots = [robot];
  // The original airborne turn recorded these encoders with its hotel already
  // assigned to the wrist. Measure those two surfaces before granting any load.
  robot.pose = {t: [7.360925154, 13.106373461, -.000674201], q: [.002790607, .000813312, -.999955453, .008980128]};
  robot.roll_rad = -.001576458; robot.pitch_rad = .005595602; robot.yaw_rad = -3.123636492;
  robot.linear_vel_mps = [.769496860, .022457412, 0]; robot.angular_vel_rps = [0, 0, .007999029];
  robot.joints.mech_clock_s = 131.133019551; robot.joints.gait_phase = 823.933061730;
  robot.joints.waist_yaw_rad = .000639922;
  robot.joints.leg_angles_rad = {
    "left.hip.yaw": .001915264, "left.hip.roll": -.022102832, "left.hip.pitch": .354528701,
    "left.knee": -.525831879, "left.ankle.pitch": .171306261, "left.ankle.roll": .022113551,
    "right.hip.yaw": -.001168799, "right.hip.roll": -.028952327, "right.hip.pitch": .089059719,
    "right.knee": -.677955177, "right.ankle.pitch": .462119471, "right.ankle.roll": .029004736,
  };
  const packet = controller.snapshot();
  cadFleet.sync(packet.robots, robot.id, null, false);
  const gait = cadFleet.saveWorkGrip(robot.id)!;
  const left = [.444661596, .006709708, -.070233365, 1.131124141, .505540686, -.778173560, .627962267,
    -.748477064, -.860748623, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.613227539, -.542718506, -.651262207];
  expect(cadFleet.restoreWorkGrip(robot.id, {...gait, hand: 1, activeMask: 2, angles: [gait.angles[0]!, left],
    waistPitch: -.035, carryAttitude: [-.075163637, .169061936, -.435076763, .881179153]})).toBe(true);
  const vis = cadFleet.visuals.get(robot.id)!;
  vis.container.updateWorldMatrix(true, true);
  const shoulder = vis.posed.find(p => p.link.name === "left.shoulder.roll")!;
  const elbow = vis.posed.find(p => p.link.name === "left.elbow")!;
  expect(solidGap(bodyLinkShapes(shoulder.link)[0]!, poseFromThreeMatrix(shoulder.node.matrixWorld),
    bodyLinkShapes(elbow.link)[2]!, poseFromThreeMatrix(elbow.node.matrixWorld)).gap).toBeGreaterThan(0);
  const pan = localProps.cargo.get("pasta-pan")!;
  pan.position.set(6.690165941, .983536960, -12.845221032);
  pan.quaternion.set(.004336517, .999362706, .001064985, -.035415278);
  pan.updateWorldMatrix(true, true);
  const prop = {id: "pasta-pan", mesh: pan, holder: null};
  contacts.resolve(cadFleet, packet, packet, [], state => cadFleet.sync(state.robots, robot.id, null, false),
    [prop], new Map([[robot.id, prop.id]]), STEP_S, []);
  const pads = contacts.grasp.pinchWitnesses(robot.id, prop.id, cadFleet, contacts.world.skin);
  expect(pads).not.toBeNull();
  expect(Math.max(pads!.thumb.gap_m, pads!.index.gap_m)).toBeGreaterThan(0);
  expect(contacts.grasp.opposedPinch(robot.id, prop.id, cadFleet)).toBe(false);
  cell.dispose();
}

async function driveLoadedPastaToPass() {
  const picked = await pickUpSupportedPasta(true);
  const {cell, robot, pan, controller, contacts, cadFleet} = picked;
  const beanSupport = contacts.world.restingSupport("beans", null, "fx_range_6b_1", .002, .95);
  expect(beanSupport?.b.fixture).toBe("fx_range_6b_1");
  expect(contacts.world.fixtureSolids("vessel:stockpot-pasta").length).toBeGreaterThan(280);
  const dock: [number, number] = [5.891, 13.221500006];
  let packet = picked.packet;
  const initialPan = pan.getWorldPosition(new Vector3());
  let waistHits = 0, lostGrips = 0, ticks = 0, maxEffort = 0;
  const atPass = () => Math.hypot(robot.pose.t[0] - dock[0], robot.pose.t[1] - dock[1]) <= .008 && controller.isTaskDocked(robot.id);
  while (ticks++ < 1800 && !atPass()) {
    cell.beforeStep(STEP_S, packet);
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    const step = contacts.last!.agents.get(robot.id)!;
    if (step.fraction < 1 && step.contacts.some(c => c.a.link === "waist.pitch" && c.b.link === "left.shoulder.roll")) waistHits++;
    if (!contacts.grasp.opposedPinch(robot.id, "pasta-pan", cadFleet)) lostGrips++;
    for (const a of packet.robots[0]!.mechanics.actuators) {
      const ratio = "force_n" in a ? a.force_n / a.max_force_n : a.torque_nm / a.max_torque_nm;
      maxEffort = Math.max(maxEffort, Math.abs(ratio));
    }
  }
  expect(atPass()).toBe(true);
  return {...picked, dock, packet, initialPan, waistHits, lostGrips, maxEffort};
}

test("the loaded Optimus retains its opposed grasp through the turn onto the pasta pass", async () => {
  await checkRecordedPastaGrip();
  const {cell, controller, robot, dock, pan, lot, packet, initialPan, waistHits, lostGrips, maxEffort} = await driveLoadedPastaToPass();
  expect(waistHits).toBe(0);
  expect(controller.isTaskDocked(robot.id)).toBe(true);
  expect(Math.hypot(robot.pose.t[0] - dock[0], robot.pose.t[1] - dock[1])).toBeLessThanOrEqual(.008);
  expect(pan.getWorldPosition(new Vector3()).distanceTo(initialPan)).toBeGreaterThan(1);
  expect(lostGrips).toBe(0);
  expect(lot.holder).toBe(robot.id);
  expect(packet.robots[0]!.payload?.mass_kg).toBeCloseTo(2.610408291, 7);
  expect(maxEffort).toBeGreaterThan(0);
  expect(maxEffort).toBeLessThanOrEqual(1 + 1e-9);
  cell.dispose();
}, 65_000);

test.each([30, 32])("the P95 cook lowers soup beside the parked pasta pan without trapping the right little finger at %i Hz", async hz => {
  const {lab, stations, localProps, cell, controller, cadFleet, contacts} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "pass");
  localProps.update(batch);
  const id = "chef-line", dt = 1 / hz, packet = controller.snapshot();
  const job = {id: "soup-pass", worker: id, phase: "deliver", station: "pass", progress: 0} as const;
  batch.assignments.set(id, job);
  Object.assign(batch.lots["soup-pan"], {at: "soup", kg: 5.339187949, holder: id});
  const load = localProps.loadFor(batch, id)!;
  const nominal = localProps.soupPassPlan(batch, job)!;
  expect(load.kg).toBeCloseTo(batch.lots["soup-pan"].kg + .82, 8);
  // Measured Optimus set-down and P95 stance on each clock in the delayed minestrone shift.
  const at = hz === 30 ? {x: 5.1892353734, y: 13.4006372726, yaw: stations.pass.yaw}
    : {x: 5.1893518122, y: 13.4007685068, yaw: stations.pass.yaw};
  const parked: RigidPose = hz === 30 ? {
    p: [5.727766713001345, 13.922884792041163, .9166037542090069],
    q: [.0027860203630958313, .0017295204070132963, .7082997049895439, .7059042249210749],
  } : {
    p: [5.722452787914196, 13.924199757661324, .9172575141468257],
    q: [.004915271898426833, .0033694120396464693, .7094924446123835, .7046878445117496],
  };
  const nominalPastaX = localProps.cargo.get("pasta-pan")!.position.x;
  // Extra room beside the right hand must not pull the soup away from its mark.
  localProps.accept("pasta-pan", planarPose(5.78, parked.p[1], at.yaw, parked.p[2]));
  localProps.update(batch);
  expect(localProps.soupPassPlan(batch, job)).toEqual(nominal);
  // The short cook touches down 3.2 mm inside the pasta mark at 30 Hz.
  // Keep the soup in reach for the last two-handed pour.
  const settled = planarPose(5.747809299945826, 13.902390019989499, at.yaw, .9164743057151186);
  localProps.accept("pasta-pan", settled);
  localProps.update(batch);
  expect(localProps.soupPassPlan(batch, job)).toEqual(nominal);
  localProps.accept("pasta-pan", parked);
  localProps.update(batch);
  const adjusted = localProps.soupPassPlan(batch, job)!;
  expect(adjusted.stancePoint).toEqual(nominal.stancePoint);
  expect(nominal.target.x - adjusted.target.x).toBeCloseTo(nominalPastaX - parked.p[0], 7);
  expect(adjusted.leftTarget.distanceTo(adjusted.target)).toBeCloseTo(Math.hypot(.249, .190), 7);
  const worker = cell["crew"];
  // Aim at the stale mark once to prove the finger blocks that descent.
  // Straddle the 80 mm clearance by 0.1 mm, avoiding rounding at equality.
  const inside = planarPose(nominalPastaX - .0071, settled.p[1], at.yaw, settled.p[2]);
  const outside = planarPose(nominalPastaX - .0069, settled.p[1], at.yaw, settled.p[2]);
  for (const [pose, trapped] of [[parked, true], [parked, false], [inside, false], [outside, false]] as const) {
    localProps.accept("pasta-pan", pose);
    localProps.update(batch);
    const plan = trapped ? nominal : localProps.soupPassPlan(batch, job)!;
    if (pose === outside) expect(plan).toEqual(nominal);
    if (pose === inside) expect(nominal.target.x - plan.target.x).toBeCloseTo(.0071, 7);
    const dispatch = (seq: number, lift: number) => {
      const point = (v: Vector3) => ({x: v.x, y: -v.z, z: v.y + lift});
      worker.dispatch({staff_id: id, preset: "p95", seq, at, goal: at, activity: "prep",
        gesture: "touch", carry_hand: "both", preserve_work_grip: seq > 1,
        work_point: point(plan.target), left_work_point: point(plan.leftTarget),
        load: {id: "soup-pan", mass_kg: load.kg, size_m: load.size_m!}});
    };
    dispatch(1, .085);
    for (let i = 0; i < 2 * hz; ++i) worker.step(dt);
    const centre = plan.target.clone().lerp(plan.leftTarget, .5);
    localProps.accept("soup-pan", planarPose(centre.x, -centre.z, at.yaw, stations.pass.work[2] + .089));
    dispatch(2, -.004);
    let stop: AgentResolution | undefined;
    for (let i = 0; i < hz; ++i) {
      const motion = worker.propose(dt);
      const pans = localProps.physical(batch, motion).filter(p => p.id === "soup-pan" || p.id === "pasta-pan");
      contacts.resolve(cadFleet, packet, packet, motion, () => {}, pans, new Map([[id, "soup-pan"]]), dt, []);
      const step = contacts.last?.agents.get(id);
      const held = step?.carried["soup-pan"];
      if (!step || !held) throw new Error("Lost the loaded soup pan during descent");
      localProps.accept("soup-pan", held);
      worker.commitFraction(id, step.fraction);
      expect(localProps.hotPan.atGrip(worker.frames()[0]!)).toBe(true);
      if (step.fraction < 1) { stop = step; break; }
    }
    if (!stop) throw new Error("Descent never reached the neighboring pan or the worktop");
    const blocked = stop.contacts.some(c => c.b.fixture === "vessel:pasta-pan" && /^pinky_\d+_R$/.test(c.a.link ?? ""));
    expect(blocked).toBe(trapped);
    expect(localProps.nearSeat(batch, job)).toBe(!trapped);
    expect(contacts.supportsPlacement("soup-pan", id, stations.pass.fixture)).toBe(!trapped);
    expect(contacts.supportsResting("pasta-pan", stations.pass.fixture)).toBe(true);
    worker.release(id);
    contacts.reset();
  }
  cell.dispose();
}, 30_000);

test("Optimus sets the full pasta hotel on the steel pass and backs its open hand clear", async () => {
  const {cell, batch, controller, cadFleet, contacts, robot, pan, lot} = await driveLoadedPastaToPass();
  const id = robot.id, table = "fx_preptable_prep_4", position = new Vector3();
  let packet = controller.snapshot(), landing: Vector3 | undefined, releaseRoot: Vec3 | undefined;
  let supportedWhileHeld = false, lostGrips = 0, drift = 0, retreat = 0;
  expect(controller.isTaskDocked(id)).toBe(true);
  for (let i = 0; i < 900; i++) {
    cell.beforeStep(STEP_S, packet);
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    if (lot.holder === id) {
      supportedWhileHeld ||= contacts.supportsPlacement("pasta-pan", id, "preptable-prep-4");
      if (!contacts.grasp.opposedPinch(id, "pasta-pan", cadFleet)) lostGrips++;
      continue;
    }
    pan.getWorldPosition(position);
    landing ??= position.clone();
    releaseRoot ??= [...robot.pose.t];
    drift = Math.max(drift, position.distanceTo(landing));
    retreat = Math.hypot(robot.pose.t[0] - releaseRoot[0], robot.pose.t[1] - releaseRoot[1]);
    if (!cell.snapshot()!.releases.some(r => r.id === id && r.object === "pasta-pan") && retreat > .20) break;
  }
  expect(lostGrips).toBe(0);
  expect(supportedWhileHeld).toBe(true);
  expect(lot.at).toBe("pass");
  expect(lot.holder).toBeNull();
  expect(batch.completed.has("pasta-pass")).toBe(true);
  expect(packet.robots[0]!.payload).toBeUndefined();
  const support = contacts.world.restingSupport("pasta-pan", null, table, .002, .88);
  expect(support?.b.node).toBe(table);
  expect(support!.normal[2]).toBeGreaterThan(.88);
  expect(Math.abs(support!.gap_m)).toBeLessThanOrEqual(.002);
  expect(drift).toBeLessThan(1e-5);
  expect(retreat).toBeGreaterThan(.20);
  expect(cell.snapshot()!.releases.some(r => r.id === id && r.object === "pasta-pan")).toBe(false);
  expect(contacts.world.gapsBetween({agent: id}, {agent: "pasta-pan"}, .012)).toHaveLength(0);
  for (let tick = 0; tick < 60; tick++) {
    cell.beforeStep(STEP_S, packet);
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    const seated = contacts.world.restingSupport("pasta-pan", null, table, .002, .88);
    expect(seated?.b.node).toBe(table);
    expect(lot.holder).toBeNull();
    expect(lot.kg).toBeCloseTo(1.790408291, 7);
    drift = Math.max(drift, pan.getWorldPosition(position).distanceTo(landing!));
  }
  expect(drift).toBeLessThan(1e-5);
  cell.dispose();
}, 65_000);

test("the empty Optimus backs away from the seated pasta hotel without crossing its ankle and opposite toe", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell();
  const batch = new KitchenMealService(stations, lab, "hybrid", "soup-and-broccoli");
  cell.start("hybrid", batch.menu, batch);
  finishRecordedDrain(batch);
  batch.completed.add("pasta-pass");
  const lot = batch.lots["pasta-pan"], hotel = localProps.cargo.get("pasta-pan")!;
  lot.at = "pass";
  const landing = new Vector3(5.750931842, .915233607, -13.910956099);
  hotel.position.copy(landing);
  hotel.quaternion.set(-.001077096, .707679707, -.001059281, .706531776).normalize();
  hotel.updateWorldMatrix(true, true);
  localProps["deposited"].set("pasta-pan", {at: "pass", pose: kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld)});
  localProps.update(batch);

  // Measured unloaded chassis, encoders and open-hand target at 1497.966667 s in the mixed raw shift.
  const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot;
  controller.robots = [robot];
  const x = 5.933846827, y = 13.240360980, yaw = 1.571672930;
  robot.pose = {t: [x, y, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  robot.joints.mech_clock_s = 115.267763736;
  robot.joints.gait_phase = 724.248719497;
  robot.joints.leg_angles_rad = {
    "left.hip.yaw": .398368488, "left.hip.roll": .143426679, "left.hip.pitch": .190968815,
    "left.knee": -.568814221, "left.ankle.pitch": .377850600, "left.ankle.roll": -.143426655,
    "right.hip.yaw": -.068589028, "right.hip.roll": .012938095, "right.hip.pitch": .341293214,
    "right.knee": -.661559416, "right.ankle.pitch": .320269766, "right.ankle.roll": -.012938309,
  };
  controller.setTaskPath(id, [[x, y, 0]], "Release and retract", {yaw, toleranceM: .035});
  robot.task!.holding = true;
  let packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  const previous = cadFleet.saveWorkGrip(id)!, waistPitch = -.035114242;
  const left = [.410113004, -.000712080, -.105022786, .981519712, .467795468, -.607959535, .561525838,
    -.621595092, -.714834356, -.9, -1.035, -.9, -1.035, -.9, -1.035, -.489873001, -.419307144, -.503168572];
  cadFleet.restoreWorkGrip(id, {...previous, hand: 1, activeMask: 2, angles: [previous.angles[0]!, left], waistPitch});
  contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map(), STEP_S, []);
  cell["docks"].set(id, [x, y]);
  cell["releasing"].set(id, {job: "pasta-pass", station: "pass", object: "pasta-pan", stance: [x, y], yaw, waistPitch,
    target: new Vector3(5.750328765, 1.016134876, -13.533636313),
    wristAtRelease: new Quaternion(-.360510086, .742437179, -.257131989, .502695388).normalize()});
  const vis = cadFleet.visuals.get(id)!, ankle = vis.posed.find(p => p.link.name === "left.ankle.roll")!,
    toe = vis.posed.find(p => p.link.name === "right.toe")!;
  const housing = bodyLinkShapes(ankle.link)[0]!, shoe = bodyLinkShapes(toe.link)[0]!;
  let exit: [number, number] | undefined, atRelease = Infinity, gap = Infinity, drift = 0, power = 0;
  const position = new Vector3();
  for (let i = 0; i < 180; i++) {
    cell.beforeStep(STEP_S, packet);
    const release = cell["releasing"].get(id);
    if (!release && exit) {
      atRelease = Math.hypot(robot.pose.t[0] - exit[0], robot.pose.t[1] - exit[1]);
      break;
    }
    if (release?.exit) exit = release.exit;
    packet = controller.step(STEP_S, idleCamera);
    cell.afterStep(packet);
    vis.container.updateWorldMatrix(true, true);
    gap = Math.min(gap, solidGap(housing, poseFromThreeMatrix(ankle.node.matrixWorld), shoe, poseFromThreeMatrix(toe.node.matrixWorld)).gap);
    drift = Math.max(drift, hotel.getWorldPosition(position).distanceTo(landing));
    power = Math.max(power, packet.robots[0]!.lie_control.power_w);
  }
  expect(exit).toBeDefined();
  expect(Math.hypot(exit![0] - 5.608862964, exit![1] - 12.914806854)).toBeLessThan(.0001);
  expect(atRelease).toBeLessThanOrEqual(.065);
  expect(Math.hypot(robot.pose.t[0] - x, robot.pose.t[1] - y)).toBeGreaterThan(.35);
  expect(gap).toBeGreaterThan(contacts.world.skin);
  expect(power).toBeGreaterThan(0);
  expect(lot.holder).toBeNull();
  expect(packet.robots[0]!.payload).toBeUndefined();
  expect(drift).toBeLessThan(1e-5);
  expect(contacts.world.restingSupport("pasta-pan", null, "fx_preptable_prep_4", .002, .88)?.b.node).toBe("fx_preptable_prep_4");
  cell.dispose();
});

for (const mode of ["stalled", "graze", "transient-stop", "wet-D3"] as const) {
  test(`Optimus releases the pasta pan on the pass from the measured D0 world state (${mode})`, async () => {
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const {lab, stations, controller, cadFleet, contacts, cell, localProps} = await fittedWorkcell("cold-start");
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    cell.start(batch.mode, batch.menu, batch);
    finishRecordedDrain(batch);
    batch.completed.add("return-veg-tray");
    batch.completed.add("pasta-pass");
    // Place both cooks at their measured D0 positions (dish and range aisles, away from the serving pass).
    for (const [staff_id, preset, at] of [
      ["chef-prep", "p50", {x: 10.008291673249195, y: 17.983271324061437, yaw: 1.5707963267948966}],
      ["chef-line", "p95", {x: 13.84965877974466, y: 12.7265237947253, yaw: 1.556262622311741}],
    ] as const) {
      cell["crew"].dispatch({staff_id, seq: 1, preset, at, goal: at, activity: "walk"});
    }
    cell["people"] = cell["crew"].frames();
    const lot = batch.lots["pasta-pan"], hotel = localProps.cargo.get("pasta-pan")!;
    lot.at = "pass";
    // Measured cold D0 wet-floor world shift at tick 28141 (1602.033 s): left.hand.thumb.ip #2 sits 0.502 mm
    // from vessel:pasta-pan body #1 with accepted 0 while letGo tries to finish opening to 55 mm.
    const panNorthOffsetM = mode === "transient-stop" ? .005 : mode === "graze" ? .0006 : 0;
    const panPose: RigidPose = {
      p: [5.7302437797372425, 13.923054617295017 + panNorthOffsetM, .9172350962482808],
      q: [.0048959242529452015, .0032386154551563564, .7093390008993142, .7048430485567733],
    };
    localProps["deposited"].set("pasta-pan", {at: "pass", pose: panPose});
    localProps.update(batch);
    const landing = hotel.getWorldPosition(new Vector3());

    const robot = controller.robots.find(r => r.archetype_id === "optimus")!, {id} = robot;
    controller.robots = [robot];
    const x = 5.936113944181095, y = 13.243994988298237, yaw = 1.5703963199880948;
    robot.pose = {t: [x, y, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
    robot.yaw_rad = yaw;
    robot.roll_rad = .0000013580464335065108;
    robot.pitch_rad = .000013972560236975271;
    robot.joints.physics = "frankensim-world";
    robot.joints.world_root = [.000008973984596316598, .0000036584722273858006, .967002524729237];
    robot.joints.world_settled = true;
    robot.joints.leg_angles_rad = {
      "waist.yaw": -.0000008168219991204355, "waist.pitch": .03319199785114863,
      "left.hip.yaw": .002423366623594362, "left.hip.roll": -.004494690131484497,
      "left.hip.pitch": .34916378062588854, "left.knee": -.653029631105119,
      "left.ankle.pitch": .30382090597237993, "left.ankle.roll": .004537319198663261, "left.toe": .012643980536978782,
      "right.hip.yaw": -.038581010968711554, "right.hip.roll": .005182858582288821,
      "right.hip.pitch": .3508178609187582, "right.knee": -.6527319648740717,
      "right.ankle.pitch": .3018469693718843, "right.ankle.roll": -.0051366768124892085, "right.toe": .013801388077475442,
    };
    const stance: [number, number] = [5.936114259113255, 13.24399061564023], dockYaw = 1.570394329441993;
    controller.setTaskPath(id, [[...stance, 0]], "Release and retract", {yaw: dockYaw, toleranceM: .035});
    robot.task!.holding = true;
    let packet = controller.snapshot();
    cadFleet.sync(packet.robots, id, null, false);
    const previous = cadFleet.saveWorkGrip(id)!, waistPitch = .033193896928719185;
    const right = [.04725182826980393, -.08965248006267361, .037700047653434404, .20948300924060256,
      -.00007014270888307363, .05026264236878947, .0484263622824344, .2055689690897116, .23703115452117327,
      .2567958131736912, .2962330074044235, .25689009049905726, .296274576683834, .25717413731255073,
      .29639963856489815, .47771314960078615, .21976799173397393, .26284224363850694];
    const left = [.4916530601226974, -.08984327241012077, .19877178987374294, .7769968899317719,
      .030167739305811275, -.650298046437447, .3359251126476876, -.43213813643438515, -.4969588568995418,
      -.9, -1.035, -.9, -1.035, -.9, -1.035, -.41391222319219745, -.2664791508203117, -.31977498098437407];
    const grip = {...previous, hand: 1, activeMask: 2, angles: [right, left], waistPitch, waistYaw: 0};
    expect(cadFleet.restoreWorkGrip(id, grip)).toBe(true);
    let world: WorldFleet | undefined;
    if (mode === "wet-D3") {
      const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
      bindings.initSync({module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
      // Settle with the working arm raised, then lower it to the recorded
      // pose. Starting in the walking pose swings it up through the table.
      const arm = cadFleet.workArmAngles(id)!, model = worldRobotModels().optimus!;
      const raised = {...arm, "left.shoulder.pitch": arm["left.shoulder.pitch"]! + .25};
      const optimus = {...model, restAngles: {...model.restAngles, ...raised}};
      world = new WorldFleet(bindings, {optimus}, await asset("world/fixture_twins.json").json(),
        {floorZones: parseFloorZones("shift")});
      controller.useWorldPhysics(new DelayedWorldPhysics(world, 3));
      controller.armPosture = () => raised;
      for (let i = 0; i < 150; i++) packet = controller.step(STEP_S, idleCamera);
      controller.armPosture = () => arm;
      for (let i = 0; i < 100; i++) packet = controller.step(STEP_S, idleCamera);
      controller.armPosture = who => cadFleet.workArmAngles(who);
      cadFleet.sync(packet.robots, id, null, false);
      expect(cadFleet.restoreWorkGrip(id, grip)).toBe(true);
      expect(world.read(id)?.bumper.sinceSpawn.contacts).toBe(0);
    }
    contacts.resolve(cadFleet, packet, packet, [], () => {}, localProps.physical(batch), new Map([[id, "pasta-pan"]]), STEP_S, []);
    const table = "fx_preptable_prep_4";
    expect(contacts.world.restingSupport("pasta-pan", null, table, .002, .88)?.b.node).toBe(table);
    const initThumb = contacts.world.gapsBetween(
      {agent: id, link: "left.hand.thumb.ip", shape: [2]},
      {agent: "pasta-pan", shape: [1]},
      .015,
    )[0];
    expect(initThumb).toBeDefined();
    if (mode === "stalled") {
      expect(initThumb!.gap_m).toBeCloseTo(.000502, 5);
      expect(initThumb!.normal[1]).toBeLessThan(-.95);
    }

    const transientFixture = "transient-release-stop";
    if (mode === "transient-stop") {
      // Place a physical stop ~1.4 mm north of the opening thumb tip (clear at start, hit on tick 0 only).
      const pt = initThumb!.point;
      contacts.world.addFixture(transientFixture, [{
        shape: {kind: "box", c: [pt[0], pt[1] - .0008, pt[2]], half: [.025, .0005, .025]},
      }]);
      const pre = contacts.world.gapsBetween({agent: id, link: "left.hand.thumb.ip", shape: [2]}, {fixture: transientFixture}, .01)[0];
      expect(pre && pre.gap_m).toBeGreaterThan(.0005);
    }
    cell["docks"].set(id, [5.941, 13.243539443235015]);
    cell["releasing"].set(id, {
      job: "pasta-pass", station: "pass", object: "pasta-pan", stance, yaw: dockYaw, waistPitch,
      target: new Vector3(5.734341682896606, 1.0164238885713475, -13.544971815855048),
      wristAtRelease: new Quaternion(-.3557703333737843, .7328825935721445, -.2905395943180832, .5018937318432628).normalize(),
    });

    const hand = new Vector3(), position = new Vector3();
    const {static_aabbs} = controller.map;
    const opposite = static_aabbs.find(b => b.id === "preptable-prep-2")!;
    const pass = static_aabbs.find(b => b.id === stations.pass.fixture)!;
    const exitFootprint = dockedChassisFootprint(dockYaw, ARCHETYPE_CATALOG.optimus!);
    let sawInitialStop = false, sawRelief = false, sawTransientStop = false, sawOpenBeforeExit = false;
    let exited = false, released = false, drift = 0, lowHandTicks = 0;
    try {
      for (let tick = 0; tick < 210; tick++) {
        if (mode === "transient-stop" && tick === 1) contacts.world.removeFixture(transientFixture);
        const beforeExit = Boolean(cell["releasing"].get(id)?.exit);
        cell.beforeStep(STEP_S, packet);
        const relBeforeStep = cell["releasing"].get(id);
        if (relBeforeStep?.exit && !beforeExit) {
          expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
          expect(cadFleet.workContactReached(id, hand, .055)).toBe(true);
          expect(contacts.world.gapsBetween({agent: id}, {agent: "pasta-pan"}, .055 / 2)).toHaveLength(0);
          expect(relBeforeStep.exit[1] - opposite.max_m[1]).toBeGreaterThan(exitFootprint.halfY);
          sawOpenBeforeExit = true;
          exited = true;
        }
        packet = controller.step(STEP_S, idleCamera);
        cell.afterStep(packet);
        const motion = contacts.last?.agents.get(id);
        if (world) {
          const reading = world.read(id)!;
          expect(reading.fallen).toBe(false);
          const hit = reading.bumper;
          if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
            throw new Error(`Pass strike at tick ${packet.tick}: ${JSON.stringify(hit)}`);
          }
          expect(cadFleet.readToolFrame(id, hand, new Quaternion())).toBe(true);
          if (exited && hand.y <= pass.max_m[2]) {
            // Once the knees bend, keep at least half the open jaw in
            // reserve between the tool centre and the front of the table.
            expect(pass.min_m[1] + hand.z).toBeGreaterThan(.055 / 2);
            lowHandTicks++;
          }
        } else if (tick === 0 && motion) {
          if (mode === "stalled") {
            expect(motion.fraction).toBe(0);
            expect(motion.contacts.some(c =>
              c.a.link === "left.hand.thumb.ip" && c.a.shape === 2 &&
              c.b.fixture === "vessel:pasta-pan" && c.b.shape === 1)).toBe(true);
            sawInitialStop = true;
          } else if (mode === "graze") {
            expect(motion.fraction).toBeLessThan(.95);
            expect(motion.contacts.some(c =>
              c.a.link === "left.hand.thumb.ip" && c.b.fixture === "vessel:pasta-pan" && c.b.shape === 1)).toBe(true);
            sawInitialStop = true;
          } else {
            expect(motion.fraction).toBeLessThan(.95);
            expect(motion.contacts.some(c => c.b.fixture === transientFixture && c.gap_m >= -1e-7)).toBe(true);
            expect(cell["releasing"].get(id)?.exit).toBeUndefined();
            sawTransientStop = true;
          }
        } else if (tick === 1 && motion) {
          if (mode === "transient-stop") {
            expect(motion.contacts.some(c => c.b.fixture === "vessel:pasta-pan")).toBe(false);
          } else {
            expect(motion.fraction).toBeGreaterThan(.25);
            const after = contacts.world.gapsBetween(
              {agent: id, link: "left.hand.thumb.ip", shape: [2]},
              {agent: "pasta-pan", shape: [1]},
              .02,
            )[0];
            expect(!after || after.gap_m > initThumb!.gap_m + .001).toBe(true);
            sawRelief = true;
          }
        }
        const rel = cell["releasing"].get(id);
        drift = Math.max(drift, hotel.getWorldPosition(position).distanceTo(landing));
        if (!rel) {
          released = true;
          break;
        }
      }
      if (world) {
        expect(lowHandTicks).toBeGreaterThan(0);
        expect(world.read(id)?.bumper.sinceSpawn.impulseNs).toBe(0);
        expect(cell.snapshot()?.passPanClear.pasta).toBe(true);
      } else if (mode === "transient-stop") expect(sawTransientStop).toBe(true);
      else {
        expect(sawInitialStop).toBe(true);
        expect(sawRelief).toBe(true);
      }
      expect(sawOpenBeforeExit).toBe(true);
      expect(exited).toBe(true);
      expect(released).toBe(true);
      expect(Math.hypot(robot.pose.t[0] - x, robot.pose.t[1] - y)).toBeGreaterThan(.25);
      expect(drift).toBeLessThan(1e-5);
      expect(lot.holder).toBeNull();
      expect(packet.robots[0]!.payload).toBeUndefined();
      expect(batch.pickupHandoffs).toHaveLength(0);
      expect(contacts.world.gapsBetween({agent: id}, {agent: "pasta-pan"}, .012)).toHaveLength(0);
      const support = contacts.world.restingSupport("pasta-pan", null, table, .002, .88);
      expect(support?.b.node).toBe(table);
      expect(support!.normal[2]).toBeGreaterThan(.88);
      expect(Math.abs(support!.gap_m)).toBeLessThanOrEqual(.002);
      const audit = [...contacts.grasp.audit.values()].find(a => a.worker === id && a.prop === "pasta-pan");
      expect(audit?.enforced).toBe(true);
      expect(audit?.overlapTicks.forbidden).toBe(0);
      expect(audit?.overlapTicks["past-give"]).toBe(0);
    } finally {
      if (mode === "transient-stop") contacts.world.removeFixture(transientFixture);
      if (world) controller.useWorldPhysics(null);
      cell.dispose();
    }
  }, 45_000);
}

test("only the five tactile fingertips and palm lining can deform on the active Optimus hand", () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const robot = controller.snapshot().robots.find(r => r.id === id)!;
  const cad = new KitchenCadFleet();
  cad.sync([robot], id, null, false);
  const visual = cad.visuals.get(id)!;
  const grasp = new GraspContacts(new SpatialContactWorld());
  for (const side of ["right", "left"] as const) {
    cad.setWorkTarget(id, null);
    const shoulder = visual.posed.find(({link}) => link.name === side + ".shoulder.pitch")!;
    const target = shoulder.node.getWorldPosition(new Vector3())
      .add(new Vector3(0.30, -0.16, side === "right" ? 0.06 : -0.06).applyQuaternion(visual.container.quaternion));
    for (let i = 0; i < 65 && !cad.setWorkTarget(id, target, 0.024, 0.04); i++) cad.sync([robot], id, null, false);
    expect(cad.workContactReached(id, target, 0.024)).toBe(true);
    const hand = grasp.hand(id, cad);
    expect(hand.side).toBe(side);
    expect(hand.selectors.map(s => s.link).sort()).toEqual([
      "hand.index.pip", "hand.little.pip", "hand.middle.pip", "hand.ring.pip", "hand.thumb.ip", "wrist.yaw",
    ].map(name => side + "." + name));
    for (const selector of hand.selectors) {
      // CAD solids 0 and 1 of each distal digit are the rigid pin and phalanx shell.
      expect(selector.shape).toEqual(selector.link === side + ".wrist.yaw" ? [1] : [2]);
    }
  }
});

test("a clipped Optimus wrist holds the pasta hotel still and lifts it off the formed pass without closing on the phalanx", async () => {
  const delivery = await driveLoadedPastaToPass();
  const {cell, controller, cadFleet:cad, robot, pan:hotel, localProps, batch} = delivery;
  const id = robot.id, dt = STEP_S, table = "fx_preptable_prep_4";
  let packet = delivery.packet;
  // Keep the load in the fingers which actually took it off the range. Allow
  // the service controller to align it over the table before exercising the
  // single clipped motor command independently of its next set-down command.
  let aboveTable = false;
  for (let i = 0; i < 450 && batch.lots["pasta-pan"].holder === id; i++) {
    const floor = delivery.contacts.world.restingSupport("pasta-pan", null, table, .012, .99);
    if (floor && floor.gap_m > .0015) { aboveTable = true; break; }
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleCamera);
    cell.afterStep(packet);
  }
  expect(aboveTable).toBe(true);
  expect(batch.lots["pasta-pan"].holder).toBe(id);
  expect(delivery.contacts.grasp.opposedPinch(id, "pasta-pan", cad)).toBe(true);
  const room = await model("assets/commissary_catering_3200.glb");
  const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  installEquipmentContacts(room, scene, await model("fixtures/equipment_contacts.glb"));
  room.updateMatrixWorld(true);
  const pass = new Group();
  pass.attach(room.getObjectByName("fx_preptable_prep_4")!);
  const contacts = new ServiceContacts(pass);
  const bar = hotel.getObjectByName("meal_grip")!.getWorldPosition(new Vector3());
  const original: PhysicalProp = localProps.physical(batch).find(p=>p.id==="pasta-pan")!;
  const intent = new Map([[id, original.id]]);
  function tick(target?: Vector3, width = .024) {
    let checkpoint = cad.saveWorkGrip(id);
    contacts.resolve(cad, packet, packet, [], (_, advance) => {
      cad.sync(packet.robots, id, null, false);
      if (!advance) checkpoint = cad.saveWorkGrip(id);
      else if (target) cad.setWorkTarget(id, target, width, dt, undefined, {
        precision: original.holder ? "carry" : "approach",
      });
    }, [original], intent, dt, []);
    const accepted = contacts.last!.agents.get(id)!;
    cad.restoreWorkGrip(id, checkpoint, accepted.fraction);
    if (accepted.fraction < 1) {
      cad.sync(packet.robots, id, null, false);
      const rig = cad.visuals.get(id)!;
      rig.container.updateWorldMatrix(true, true);
      for (const name of ["left.wrist.yaw", "left.hand.index.pip", "left.hand.thumb.ip"]) {
        const node = rig.posed.find(p => p.link.name === name)!.node;
        const drawn = poseFromThreeMatrix(node.matrixWorld), swept = accepted.links[name]!;
        expect(new Vector3(...drawn.p).distanceTo(new Vector3(...swept.p))).toBeLessThan(1e-9);
        expect(new Quaternion(...drawn.q).angleTo(new Quaternion(...swept.q))).toBeLessThan(1e-7);
      }
    }
    const steel = accepted.carried[original.id];
    if (steel) {
      hotel.position.set(steel.p[0], steel.p[2], -steel.p[1]);
      hotel.quaternion.set(steel.q[0], steel.q[2], -steel.q[1], steel.q[3]);
      hotel.updateMatrixWorld(true);
    }
    return accepted;
  }
  tick();
  expect(cad.saveWorkGrip(id)?.hand).toBe(1);
  expect(contacts.grasp.opposedPinch(id, original.id, cad)).toBe(true);
  expect(contacts.grasp.faults()).toHaveLength(0);
  // The distal shell stays clear while the two opposed knit pads hold the handle.
  const index = cad.visuals.get(id)!.posed.find(({link}) => link.name === "left.hand.index.pip")!.link;
  const shell = { agent: id, link: index.name, shape: bodyLinkShapeIndices(index, part => part.m === "pearl") };
  const barSolid = { agent: original.id, shape: contacts.grasp.handleOf(original.id) };
  const shellContact = () => contacts.world.gapsBetween(shell, barSolid, .018)[0]!;
  const shellGap = () => shellContact().gap_m;
  expect(shellGap()).toBeGreaterThan(0);
  expect(shellGap()).toBeLessThan(.018);
  const lower = bar.clone().add(new Vector3(.017, -.14, -.025));
  const clipped = tick(lower);
  expect(clipped.fraction).toBeGreaterThan(0);
  expect(clipped.fraction).toBeLessThan(1);
  expect(clipped.contacts.some(c =>
    c.a.agent === original.id && c.b.fixture === "fx_preptable_prep_4" && c.normal[2] > .99
  )).toBe(true);
  const seated = clipped.carried[original.id]!;
  const distance = (a: RigidPose, b: RigidPose) => new Vector3(...a.p).distanceTo(new Vector3(...b.p));
  const held = tick(), proposal = contacts.cargoMotion(original.id)!;
  expect(distance(proposal.from, proposal.to)).toBeLessThan(1e-10);
  expect(new Quaternion(...proposal.from.q).angleTo(new Quaternion(...proposal.to.q))).toBeLessThan(1e-7);
  expect(distance(seated, held.carried[original.id]!)).toBeLessThan(1e-10);
  expect(shellGap()).toBeGreaterThan(0);
  // The contact remains hard if driven farther into the steel. The same two fingers lift away freely.
  const deeper = tick(lower);
  expect(deeper.fraction).toBeLessThan(1);
  expect(deeper.contacts.some(c => c.b.fixture === "fx_preptable_prep_4")).toBe(true);
  expect(contacts.world.restingOn(original.id, deeper.carried[original.id]!, "fx_preptable_prep_4")).toBe(true);
  const lift = bar.clone().add(new Vector3(0, .065, 0));
  for (let i = 0; i < 80; i++) tick(lift);
  expect(hotel.position.y - seated.p[2]).toBeGreaterThan(.05);
  expect(contacts.grasp.opposedPinch(id, original.id, cad)).toBe(true);
  expect(contacts.grasp.faults()).toHaveLength(0);
  const turned = structuredClone(packet), angle = .24;
  turned.robots[0]!.pose_blender_m.yaw += angle;
  const turn = (from: typeof packet, to: typeof packet) => {
    contacts.resolve(cad, from, to, [], p => cad.sync(p.robots, id, null, false), [original], intent, .15, []);
    const a = contacts.last!.agents.get(id)!, steelPose = a.carried[original.id]!;
    hotel.position.set(steelPose.p[0], steelPose.p[2], -steelPose.p[1]);
    hotel.quaternion.set(steelPose.q[0], steelPose.q[2], -steelPose.q[1], steelPose.q[3]);
    hotel.updateMatrixWorld(true);
    return a;
  };
  // The production producer must move the held hotel around the chassis with its wrist.
  const startSteel = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld), freeTurn = turn(packet, turned);
  expect(freeTurn.fraction).toBe(1);
  expect(contacts.grasp.opposedPinch(id, original.id, cad)).toBe(true);
  expect(turn(turned, packet).fraction).toBe(1);
  // Place a vertical rack wire just inside the path of the farthest original flange vertex.
  // The straight chord between the two world poses misses it, while the physical midpoint cuts the wire.
  const chassis = packet.robots[0]!.pose_blender_m, pivot = planarPose(chassis.x, chassis.y, 0);
  const panInChassis = composePose(invertPose(pivot), startSteel);
  const fittedSteel = (t: number) => composePose(planarPose(chassis.x, chassis.y, t * angle), panInChassis);
  const catalog = hotel.getObjectByName('asset_nsf_hotel_pan_half_4in');
  if (!(catalog instanceof Mesh)) throw Error('missing original hotel-pan mesh');
  const vertices = catalog.geometry.getAttribute('position'), v = new Vector3(), corner = new Vector3();
  let radius = 0;
  for (let i = 0; i < vertices.count; i++) {
    v.fromBufferAttribute(vertices, i).applyMatrix4(catalog.matrixWorld);
    const r = Math.hypot(v.x - chassis.x, -v.z - chassis.y);
    if (r > radius) { radius = r; corner.set(v.x - chassis.x, -v.z - chassis.y, v.y); }
  }
  corner.applyAxisAngle(new Vector3(0, 0, 1), angle / 2);
  const rWire = .003, intrusion = .001;
  const wire: SolidShape = {kind: 'cylinder', c: [chassis.x + corner.x * (1 + (rWire - intrusion) / radius),
    chassis.y + corner.y * (1 + (rWire - intrusion) / radius), corner.z], rTop: rWire, rBottom: rWire, halfHeight: .012};
  const steel = visibleSolids(hotel);
  const wireGap = (p: RigidPose) => Math.min(...steel.map(s => solidGap(s, p, wire, null).gap));
  expect(wireGap(fittedSteel(0))).toBeGreaterThan(contacts.world.skin);
  expect(wireGap(fittedSteel(1))).toBeGreaterThan(contacts.world.skin);
  expect(wireGap(interpolatePose({from: startSteel, to: freeTurn.carried[original.id]!}, .5))).toBeGreaterThan(contacts.world.skin);
  expect(wireGap(fittedSteel(.5))).toBeLessThan(0);
  contacts.world.addFixture("overhead-rack-wire", [{shape: wire}]);
  const arrested = turn(packet, turned);
  expect(arrested.contacts.some(c => c.a.agent === original.id && c.b.fixture === "overhead-rack-wire")).toBe(true);
  expect(arrested.fraction).toBeGreaterThan(0);
  expect(arrested.fraction).toBeLessThan(.5);
  expect(wireGap(arrested.carried[original.id]!)).toBeGreaterThan(0);
  expect(distance(arrested.carried[original.id]!, fittedSteel(arrested.fraction))).toBeLessThan(1e-8);
  expect(contacts.grasp.opposedPinch(id, original.id, cad)).toBe(true);
  const atWire = projectFleetMotion(packet, turned, new Map([[id, arrested.fraction]]));
  expect(turn(atWire, packet).fraction).toBe(1);
  // A differential movement of the steel still collides with its own carrier's hard phalanx.
  const near = shellContact();
  const from = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld);
  const intoFinger = new Vector3(...from.p).addScaledVector(new Vector3(...near.normal), .018);
  original.motion = { from, to: {p: intoFinger.toArray(), q: from.q} };
  const strike = tick();
  expect(strike.fraction).toBeLessThan(1);
  expect(distance(from, strike.carried[original.id]!)).toBeCloseTo(.018 * strike.fraction, 9);
  // The hinge pin sits beside the distal shell and may meet the bar first.
  // Both are rigid; the knit pad on this same phalanx is the only compliant solid.
  const metal = {...shell, shape: bodyLinkShapeIndices(index, p => p.m === "satin" || p.m === "pearl")};
  const impact = strike.contacts.find(c => !c.compliant && c.a.agent === original.id &&
    c.b.agent === id && c.b.link === index.name && metal.shape.includes(c.b.shape!));
  expect(impact).toBeDefined();
  const barPiece = steel[impact!.a.shape!]!, metalPiece = bodyLinkShapes(index)[impact!.b.shape!]!;
  const phalanx = strike.links[index.name]!;
  const metalGap = (pose: RigidPose) => solidGap(barPiece, pose, metalPiece, phalanx).gap;
  const roundoff = 8 * Number.EPSILON * Math.max(1, ...from.p.map(Math.abs));
  expect(metalGap(from)).toBeGreaterThan(0);
  // Conservative advancement can stop just outside the steel. Only arithmetic
  // roundoff may lie inside it, even when the forward probe would cross metal.
  const stoppedGap = metalGap(strike.carried[original.id]!);
  expect(stoppedGap).toBeGreaterThanOrEqual(-roundoff);
  expect(stoppedGap).toBeLessThanOrEqual(GRASP_SURFACE_TOLERANCE_M);
  expect(contacts.world.gapsBetween(metal, barSolid, .018).every(c => c.gap_m >= -roundoff)).toBe(true);
  expect(metalGap(interpolatePose(original.motion, Math.min(1, strike.fraction + .05)))).toBeLessThan(-.0001);
  // The return proposal must retrace the stopped motion and open strictly positive clearance.
  original.motion = {from: strike.carried[original.id]!, to: from};
  const recovered = tick();
  expect(recovered.fraction).toBe(1);
  expect(distance(from, recovered.carried[original.id]!)).toBeLessThan(1e-10);
  expect(shellGap()).toBeGreaterThan(0);
  expect(contacts.world.gapsBetween(metal, barSolid, .018).every(c => c.gap_m > 0)).toBe(true);
  cell.dispose();
}, 65_000);

/**
 * The real quad-arm (CAD links, work_grip jaw and analytic arm) beside the real base tray, its grip anchor placed at
 * the grip point the service used: 0.836 m ahead of and 0.566 m above the robot's model root. Contacts and grasp
 * rules are registered as ServiceContacts registers them.
 */
function rig(enforce: boolean) {
  const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
  const grasp = new GraspContacts(world, { enforce: (kind) => enforce && kind === "quad-arm" });
  const fleet = new CommissaryFleetController(), id = fleet.robots[0]!.id;
  fleet.setRobotArchetype(id, "quad-arm");
  const robot = fleet.snapshot().robots.find((r) => r.id === id)!;
  robot.pose_blender_m = { ...robot.pose_blender_m, x: 2, y: 1, yaw: 0, roll: 0, pitch: 0 };
  const cad = new KitchenCadFleet();
  const sync = () => cad.sync([robot], id, null, false);
  sync();
  const vis = cad.visuals.get(id)!;
  world.registerAgent(articulatedRobotDef(id, vis.posed.map(({link}) => link)));
  const root = vis.modelRoot.getWorldPosition(new Vector3());
  const grip = root.clone().add(new Vector3(0.836, 0.566, 0));
  tray.position.copy(grip).sub(anchor);
  tray.updateMatrixWorld(true);
  world.registerAgent(vesselAgentDef("base", [0, 0, 0], visibleSolids(tray)));
  const handles = grasp.measure("base", tray);
  const placed = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
  world.detachVessel("base", placed);

  const links = () => {
    cad.group.updateMatrixWorld(true);
    return Object.fromEntries(vis.posed.map(({ link, node }) => [link.name, poseFromThreeMatrix(node.matrixWorld)]));
  };
  const reach = (target: Vector3, width: number) => {
    for (let i = 0; i < 90; i++) {
      sync();
      if (cad.setWorkTarget(id, target, width, 0.04)) return;
    }
    throw new Error("quad-arm did not reach its target");
  };
  /** One service tick: the grip moves toward `target` and the contact world accepts a fraction of it. */
  const step = (target: Vector3, width: number, offset?: RigidPose): AgentResolution => {
    sync();
    const prior = cad.saveWorkGrip(id);
    const base = poseFromThreeMatrix(vis.modelRoot.matrixWorld), a = links();
    world.setAgentPose(id, base, a);
    cad.setWorkTarget(id, target, width, STEP_S);
    const b = links();
    const proposal: AgentProposal = {
      id,
      root: { from: base, to: base },
      links: Object.fromEntries(Object.keys(b).map((k) => [k, { from: a[k]!, to: b[k]! }])),
    };
    // A held tray rides rigidly on the jaw's fixed pad.
    if (offset) {
      proposal.carried = {
        base: { from: composePose(a[QUAD_ARM.fixedPad]!, offset), to: composePose(b[QUAD_ARM.fixedPad]!, offset) },
      };
    }
    const r = world.resolve([proposal]).agents.get(id)!;
    cad.restoreWorkGrip(id, prior, r.fraction);
    grasp.observe();
    return r;
  };
  const pickup = new Map([[id, "base"]]), free = new Map<string, string | null>([["base", null]]);
  grasp.update(pickup, free, cad);
  const hold = () => {
    world.attachVessel("base", id);
    grasp.update(pickup, new Map([["base", id]]), cad);
    return composePose(invertPose(links()[QUAD_ARM.fixedPad]!), placed);
  };
  const audit = (): GraspPairAudit => grasp.audit.get(id + "\u0000base")!;
  const tool = () => {
    const at = new Vector3();
    cad.readToolFrame(id, at, new Quaternion());
    return at;
  };
  return { world, grasp, id, root, grip, handles, reach, step, hold, audit, tool,
    pinch: () => grasp.pinchWitnesses(id, "base", cad, GRASP_SURFACE_TOLERANCE_M) };
}

/** Close the open jaw on the bar it was placed around; the steps it took. */
function closeOnBar(r: ReturnType<typeof rig>) {
  const steps: AgentResolution[] = [];
  r.reach(r.grip.clone().add(new Vector3(-0.10, 0, 0)), 0.065);
  // Insert the open jaw around the bar along the approach, then close it.
  for (let i = 0; i < 30; i++) steps.push(r.step(r.grip, 0.065));
  for (let i = 0; i < 30; i++) steps.push(r.step(r.grip, 0.024));
  return steps;
}

test("the base tray's handle is its handling bar and cook bail, measured from their anchors and nothing else", () => {
  const r = rig(true);
  expect(r.handles.length).toBe(2);
  const solids = visibleSolids(tray);
  // Each handle solid holds a grip anchor; the brackets and the tray body hold neither.
  for (const name of ["meal_grip", "meal_grip_cook"]) {
    const at = tray.getObjectByName(name)!.getWorldPosition(new Vector3()).sub(tray.position);
    const near = r.world.solidsNear("base", [at.x, -at.z, at.y], 0).map((s) => s.shape);
    expect(near.length).toBe(1);
    expect(r.handles).toContain(near[0]!);
  }
  expect(solids.length).toBeGreaterThan(r.handles.length + 4);
});

/**
 * How far past its give a pad may start a step. The contact world stops a press exactly at the give, but a partly
 * accepted step is restored in joint space (`restoreWorkGrip`, as the workcell does), while the world interpolates
 * link poses; the next step starts from the joint-space pose. On the quad-arm jaw that differs by up to 3.6 µm.
 * Starting there, the pad may not press deeper. The audit still reports such a tick as past the give.
 */
const RESTORE_M = 1e-5;

/** Every contact of these steps: pads on the handle within their give, anything else stopped short of touching. */
function bounded(r: ReturnType<typeof rig>, steps: AgentResolution[]) {
  const pads: string[] = [QUAD_ARM.fixedPad, QUAD_ARM.movingPad];
  let pressed = 0, stopped = 0;
  for (const s of steps) {
    for (const c of [...s.contacts, ...s.touches]) {
      if (c.compliant) {
        expect(pads).toContain(c.a.link!);
        expect(r.handles).toContain(c.b.shape!);
        expect(c.gap_m).toBeGreaterThan(-PAD_GIVE_M - RESTORE_M);
        pressed++;
      } else {
        expect(c.gap_m).toBeGreaterThan(0);
        stopped++;
      }
    }
  }
  return { pressed, stopped };
}

test("the real quad-arm closes its rubber pads on the measured bar by at most their give", () => {
  const r = rig(true);
  const steps = closeOnBar(r);
  const pinch = r.pinch();
  expect(pinch?.index.a.link).toBe(QUAD_ARM.fixedPad);
  expect(pinch?.thumb.a.link).toBe(QUAD_ARM.movingPad);
  expect(pinch?.index.b.shape).toBe(pinch?.thumb.b.shape);
  // The open jaw goes around the bar; its fixed finger, 20 mm past the pads, is stopped at the tray's wall short of
  // the anchor, and the pads close on the bar from there.
  const seen = bounded(r, steps);
  expect(seen.pressed).toBeGreaterThan(0);
  const wall = steps.flatMap((s) => s.contacts).find((c) => !c.compliant);
  expect(wall?.a.link).toBe("arm.wrist.roll");
  expect(r.handles).not.toContain(wall!.b.shape!);
  expect(r.tool().distanceTo(r.grip)).toBeLessThan(HANDLE_TOLERANCE_M);
  // Squeezing a 24 mm bar to 12 mm: the pads stop pressed in by the give, and are reported doing so.
  let stopped: AgentResolution | undefined;
  for (let i = 0; i < 20; i++) {
    const s = r.step(r.grip, 0.012);
    if (s.fraction < 1) stopped ??= s;
  }
  expect(stopped).toBeDefined();
  expect(stopped!.contacts.every((c) => c.compliant && r.handles.includes(c.b.shape!))).toBe(true);
  // The stopping step's accepted pose holds the pad exactly at its give.
  const stop = stopped!.contacts.find((c) => c.toi > 0)!;
  expect(stop.gap_m).toBeCloseTo(-PAD_GIVE_M, 9);
  bounded(r, [stopped!]);
  const a = r.audit();
  expect(a.enforced).toBe(true);
  expect(a.overlapTicks.forbidden).toBe(0);
  expect(a.deepest["pad-on-handle"]).toBeLessThan(-0.001);
  // Held at the give, the joint-space restore leaves the pad a few micrometres past it, and the audit says so.
  expect(a.deepest["past-give"]).toBeLessThan(-PAD_GIVE_M - 1e-6);
  expect(a.deepest["past-give"]).toBeGreaterThan(-PAD_GIVE_M - RESTORE_M);
});

test("the closed jaw slips along the bar and over its shorter brackets without crossing them", () => {
  const r = rig(true);
  closeOnBar(r);
  // The brackets are 20 mm tall on a 24 mm bar: the pads pass above and below them, and graze, never cross, a corner.
  const along = r.grip.clone().add(new Vector3(0, 0, 0.05));
  const steps: AgentResolution[] = [];
  for (let i = 0; i < 40; i++) steps.push(r.step(along, 0.024));
  const seen = bounded(r, steps);
  expect(seen.pressed).toBeGreaterThan(0);
  expect(seen.stopped).toBeGreaterThan(0);
  expect(r.tool().distanceTo(along)).toBeLessThan(0.002);
  const a = r.audit();
  expect(a.overlapTicks["past-give"] + a.overlapTicks.forbidden).toBe(0);
});

test("pressed across the bar, a pad stops at its give; the legacy exemption lets it through and the audit flags it", () => {
  const press = (enforce: boolean) => {
    const r = rig(enforce);
    closeOnBar(r);
    const start = r.tool(), down = start.clone().add(new Vector3(0, -0.012, 0));
    const steps: AgentResolution[] = [];
    for (let i = 0; i < 20; i++) steps.push(r.step(down, 0.024));
    return { r, steps, moved: start.distanceTo(r.tool()) };
  };
  const held = press(true), legacy = press(false);
  // The upper pad bears on the top of the bar: refused once it is in by the give, and reported as a press.
  const stop = held.steps.find((s) => s.fraction < 1);
  expect(stop).toBeDefined();
  expect(stop!.contacts.some((c) => c.compliant && c.a.link === QUAD_ARM.movingPad)).toBe(true);
  bounded(held.r, held.steps);
  expect(held.moved).toBeLessThan(PAD_GIVE_M + 0.001);
  expect(held.r.audit().overlapTicks.forbidden).toBe(0);
  expect(held.r.audit().deepest["past-give"]).toBeGreaterThan(-PAD_GIVE_M - RESTORE_M);
  // Exempt, the same command drives the pad through the bar: what a bounded grasp refuses, the audit measures.
  expect(legacy.moved).toBeGreaterThan(0.01);
  const a = legacy.r.audit();
  expect(a.enforced).toBe(false);
  expect(Math.min(a.deepest["past-give"], a.deepest.forbidden)).toBeLessThan(-0.005);
});

test("the loaded quad-arm stops its elbow against its shoulder before the tray reaches the chassis", () => {
  const r = rig(true);
  closeOnBar(r);
  const offset = r.hold(), back = r.root.clone().add(new Vector3(0.33, 0.15, 0));
  const steps: AgentResolution[] = [];
  for (let i = 0; i < 120; i++) steps.push(r.step(back, 0.024, offset));
  const contact = steps.find(s => s.fraction < 1)?.contacts.find(c => !c.compliant);
  expect(steps[0]!.fraction).toBe(1);
  expect(contact?.a.agent).toBe(r.id);
  expect(contact?.b.agent).toBe(r.id);
  expect([contact?.a.link, contact?.b.link].sort()).toEqual(["arm.elbow.pitch", "arm.shoulder.pitch"]);
  expect(contact!.gap_m).toBeGreaterThanOrEqual(-1e-8);
  expect(r.audit().overlapTicks.forbidden).toBe(0);
});

test("the carried tray stops at the steel chassis when the load itself is first to collide", () => {
  // Replay the measured bumper and tray motion from the original inward carry in isolation.
  // In the complete assembly the elbow meets the shoulder four ticks before this motion.
  const body = makers["quad-arm"]!(false), base = body.links.find(l => l.name === "base")!;
  const bumper = bodyLinkShapes(base), trayShapes = visibleSolids(tray);
  const chassis: RigidPose = {p: [2, 1, .4305162798], q: [Math.SQRT1_2, 0, 0, Math.SQRT1_2]};
  const motion = {from: planarPose(2.563526938, 1, 0, .5116387925), to: planarPose(2.504000006, 1, 0, .4985162798)};
  const replay = (sweep: boolean) => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: "quad", kind: "robot", links: [{id: base.name, shapes: bumper}]});
    world.registerAgent(vesselAgentDef("tray", [0, 0, 0], trayShapes));
    world.setAgentPose("quad", chassis);
    world.setAgentPose("tray", motion.from);
    world.attachVessel("tray", "quad");
    if (sweep) world.sweepCarried("quad");
    const stationary = {from: chassis, to: chassis};
    return world.resolve([{id: "quad", root: stationary, links: {base: stationary}, carried: {tray: motion}}]).agents.get("quad")!;
  };
  const swept = replay(true), unswept = replay(false);
  const hit = swept.contacts.find(c => c.a.agent === "tray" && c.b.agent === "quad");
  expect(hit?.b.link).toBe(base.name);
  expect(swept.fraction).toBeGreaterThan(0);
  expect(swept.fraction).toBeLessThan(1);
  const gap = (pose: RigidPose) => solidGap(trayShapes[hit!.a.shape]!, pose, bumper[hit!.b.shape]!, chassis).gap;
  expect(gap(motion.from)).toBeGreaterThan(.0015);
  expect(gap(swept.carried.tray!)).toBeCloseTo(.0015, 7);
  expect(unswept.fraction).toBe(1);
  expect(gap(unswept.carried.tray!)).toBeLessThan(-.002);
});

const pantryDelivery = "the pantry pair separates and the loaded arm dog delivers at %i Hz";
test.each([30, 32])(pantryDelivery + " (m98lu)", async hz => {
  // Match the three-camera fleet without changing the other cases' mesh registry.
  const {kitchenRobotBody} = await import("./kitchen/contact_footprints");
  const {addPack, meshesReady} = await import("./figures/three-kit");
  const g1 = kitchenRobotBody("g1");
  if (!meshesReady(g1)) {
    if (!process.env.FROB_PANTRY_MESH) {
      const child = Bun.spawn([process.execPath, "test", import.meta.path, "-t", pantryDelivery.replace("%i", String(hz))], {
        env: {...process.env, FROB_PANTRY_MESH: "1"}, stdio: ["inherit", "inherit", "inherit"], timeout: 145_000,
      });
      expect(await child.exited).toBe(0);
      expect(meshesReady(g1)).toBe(false);
      return;
    }
    const {MeshoptDecoder} = await import("three/examples/jsm/libs/meshopt_decoder.module.js");
    await MeshoptDecoder.ready;
    const pack = await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer();
    addPack("g1", new Uint8Array(pack), MeshoptDecoder);
    expect(meshesReady(g1)).toBe(true);
  }
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {lab, stations, controller, cadFleet, contacts, cell} = await fittedWorkcell("cold-start");
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  // Isolate the two pantry jobs. Introduce the bean pickup at the measured
  // crossing only once the dog has actually grasped the carton.
  for (const done of ["board-setup", "base", "water", "produce", "beans", "wash", "board",
    "soup-water", "knife", "load-veg", "return-veg-tray"] as const) batch.completed.add(done);
  batch.lots.base.at = "soup";
  batch.lots.produce.at = "soup";
  cell.start("hybrid", "minestrone", batch);
  try {
    const dt = 1 / hz, id = "quad-arm-01", cook = "chef-line";
    const lot = batch.lots["dry-pasta"], kg = lot.kg;
    const dog = controller.robots.find(r => r.id === id)!;
    let packet = controller.snapshot(), routed = false, staged = false;
    let torsoFraction = 1, stopped = false, separated = false, loaded = 0;
    for (let tick = 0; tick < 140 * hz; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleCamera);
      cell.afterStep(packet);
      const a = batch.assignments.get(id);
      // Send the carrier along the witnessed east aisle instead of the
      // bypass. No new path or pose is imposed after the encounter.
      if (!routed && a?.id === "dry" && a.phase === "deliver" &&
          cell["withdrawals"].get(id)?.cleared && cell["traffic"]?.current(id)?.state === "go") {
        expect(lot.holder).toBe(id);
        routed = true;
        controller.setTaskPath(id, [[11.42,1.145,0], [13.25,1.63,0], [13.3,6.1,0], [13.547,9.533,0]],
          batch.label("dry"), {yaw: 0, toleranceM: .008});
      }
      if (routed && !staged && dog.pose.t[0] > 11.68) {
        staged = true;
        const at = {x: 12.70003590893, y: 1.77151953753, yaw: -2.52124706998};
        const probe = new KitchenStaffCrew(cell["rigs"]);
        expect(probe.dispatch({staff_id: cook, seq: 1, preset: "p95", at, goal: at, activity: "walk"})).toBe(true);
        const seed = probe.propose(dt)[0]!, pose = staffProposal(seed);
        const links = Object.fromEntries(Object.entries(pose.links).map(([k, v]) => [k, v.from]));
        contacts.world.setAgentPose(cook, pose.root.from, {...links, ...seed.hands?.from});
        cell["crew"]["members"].set(cook, probe["members"].get(cook)!);
        cell["people"] = cell["crew"].frames();
        cell["waiting"].set(cook, [at.x, at.y]);
        expect(batch.lots.beans).toMatchObject({at: "pantry", holder: null});
        expect(batch.assignments.has(cook)).toBe(false);
        batch.completed.delete("beans");
        batch.assignments.set(cook, {id: "beans", worker: cook, phase: "collect", progress: 0, station: "pantry"});
      }
      const motion = contacts.last?.agents.get(id);
      if (motion?.carried["dry-pasta"]) {
        loaded++;
        expect(contacts.grasp.opposedPinch(id, "dry-pasta", cadFleet)).toBe(true);
        expect(lot.kg).toBe(kg);
        if (!staged) continue;
        const strike = motion.contacts.find(c => c.a.agent === "dry-pasta" && c.b.agent === cook);
        if (strike) {
          expect(strike.gap_m).toBeGreaterThanOrEqual(-1e-4);
          // At 30 Hz the carton creeps along the torso and stops on the
          // forearm. At 32 Hz the torso itself arrests the carrier.
          if (strike.b.link === "torso_lower" && strike.a.shape === 1) {
            torsoFraction = Math.min(torsoFraction, motion.fraction);
          }
          if (torsoFraction < 1 && motion.fraction === 0) stopped = true;
        } else if (stopped && motion.fraction === 1 && dog.pose.t[1] > 3) {
          separated = true;
        }
      }
      if (batch.completed.has("dry") && batch.completed.has("beans")) break;
    }
    expect(torsoFraction).toBeLessThan(.001);
    expect(stopped).toBe(true);
    expect(separated).toBe(true);
    expect(loaded).toBeGreaterThan(hz);
    expect(batch.history, JSON.stringify(cell.snapshot()?.assignments)).toContainEqual(expect.objectContaining({id: "dry", worker: id}));
    expect(batch.history).toContainEqual(expect.objectContaining({id: "beans", worker: cook}));
    expect(batch.pickupHandoffs).toHaveLength(0);
    expect(kg).toBeCloseTo(.762738078125, 9);
    expect(lot).toMatchObject({at: "pasta", holder: null, kg});
    expect(contacts.supportsResting("dry-pasta", stations.pasta.fixture)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 150_000);

test("mobile-manipulator 1 mm compliant-give cap is enforced consistently in classify, refusedDepth, and pastaPalmContact", () => {
  const world = new SpatialContactWorld({ skin_m: .0015 });
  expect(() => new GraspContacts(world, { give_m: Number.NaN })).toThrow();
  expect(() => new GraspContacts(world, { give_m: Number.POSITIVE_INFINITY })).toThrow();
  const grasp = new GraspContacts(world, SERVICE_GRASP);
  const jawName = MOBILE_JAWS[0].finger;
  const jaw: Link = {
    name: jawName, parent: -1, joint: "fixed", at: [0, 0, 0],
    parts: [{ s: "ball", d: [.010, .010, .010], p: [0, 0, 0], m: "rubber" }],
  };
  const fleet = {
    visuals: new Map([["mm-01", { archetypeId: "mobile-manipulator", posed: [{ link: jaw }] }]]),
    saveWorkGrip: () => ({ hand: 0, activeMask: 1 }),
  };
  const at = (x: number): RigidPose => ({ p: [x, 0, 0], q: [0, 0, 0, 1] });
  world.registerAgent({ id: "mm-01", kind: "robot", links: [{ id: jaw.name, shapes: bodyLinkShapes(jaw) }] });
  world.registerAgent(vesselAgentDef("pasta-filler", [0, 0, 0], [{ kind: "sphere", c: [0, 0, 0], r: .012 }]));
  world.detachVessel("pasta-filler", at(0));
  const knob = new Group(), anchorNode = new Group();
  anchorNode.name = "control_touch";
  knob.add(anchorNode);
  expect(grasp.measure("pasta-filler", knob)).toEqual([0]);
  grasp.update(new Map([["mm-01", "pasta-filler"]]), new Map(), fleet);

  // Sum of radii = 0.010 + 0.012 = 0.022 m. Pressing 0.5 mm (within 1 mm cap) is valid pad-on-handle.
  world.setAgentPose("mm-01", at(0), { [jawName]: at(.0215) });
  const within = grasp.observe();
  expect(within).toHaveLength(1);
  expect(within[0]!.kind).toBe("pad-on-handle");
  expect(grasp.refusedDepth("mm-01", "pasta-filler", fleet)).toBe(0);
  expect(grasp.pastaPalmContact("mm-01")).toBeDefined();
  expect(grasp.faults()).toHaveLength(0);

  // Pressing 1.5 mm exceeds the 1 mm mobile-manipulator cap even though default give is 2 mm.
  world.setAgentPose("mm-01", at(0), { [jawName]: at(.0205) });
  const past = grasp.observe();
  expect(past).toHaveLength(1);
  expect(past[0]!.kind).toBe("past-give");
  expect(grasp.refusedDepth("mm-01", "pasta-filler", fleet)).toBeCloseTo(-.0005, 7);
  expect(grasp.pastaPalmContact("mm-01")).toBeUndefined();
  expect(grasp.faults()).toHaveLength(1);
});

test("GraspContacts isolates robot handles on beans and stockpot-soup and invalidates cached rules across archetype/selector swaps", () => {
  const world = new SpatialContactWorld({ skin_m: .0015 });
  const grasp = new GraspContacts(world, SERVICE_GRASP);
  const at = (x: number): RigidPose => ({ p: [x, 0, 0], q: [0, 0, 0, 1] });

  // Bug 3: beans and stockpot-soup must isolate robot vs staff handles for every robot archetype (including quad-arm).
  world.registerAgent(vesselAgentDef("beans", [0, 0, 0], [
    { kind: "sphere", c: [0, 0, 0], r: .012 },
    { kind: "sphere", c: [.10, 0, 0], r: .012 },
  ]));
  world.detachVessel("beans", at(0));
  const beansMesh = new Group(), robotAnchor = new Group(), cookAnchor = new Group();
  robotAnchor.name = "meal_grip";
  cookAnchor.name = "meal_grip_cook";
  cookAnchor.position.set(.10, 0, 0);
  beansMesh.add(robotAnchor, cookAnchor);
  grasp.measure("beans", beansMesh);
  expect(grasp.handleOf("beans", "optimus")).toEqual([0]);
  expect(grasp.handleOf("beans", "quad-arm")).toEqual([0]);
  expect(grasp.handleOf("beans", "staff")).toEqual([1]);

  world.registerAgent(vesselAgentDef("stockpot-soup", [0, 0, 0], [
    { kind: "sphere", c: [0, -.15, 0], r: .012 },
    { kind: "sphere", c: [0, .15, 0], r: .012 },
  ]));
  world.detachVessel("stockpot-soup", at(0));
  const potMesh = new Group(), gripR = new Group(), gripL = new Group();
  gripR.name = "stockpot_manifest_grip_R";
  gripR.position.set(0, 0, .15); // kitchen y = -z = -0.15 -> right staff handle
  gripL.name = "stockpot_manifest_grip_L";
  gripL.position.set(0, 0, -.15); // kitchen y = -z = +0.15 -> left staff handle
  potMesh.add(gripR, gripL);
  grasp.measure("stockpot-soup", potMesh);
  expect(grasp.handleOf("stockpot-soup", "staff")).toEqual([0]);
  expect(grasp.handleOfLeft("stockpot-soup")).toEqual([1]);
  expect(grasp.handleOf("stockpot-soup", "quad-arm")).toEqual([]);
  expect(grasp.handleOf("stockpot-soup", "optimus")).toEqual([]);

  // Bug 4: swapping archetype on the same worker/prop/handles must invalidate cached compliant rules.
  const world2 = new SpatialContactWorld({ skin_m: .0015 });
  const quadPadName = "arm.pad.fixed";
  const quadPad: Link = {
    name: quadPadName, parent: -1, joint: "fixed", at: [0, 0, 0],
    parts: [{ s: "ball", d: [.010, .010, .010], p: [0, 0, 0], m: "rubber" }],
  };
  const jawName = MOBILE_JAWS[0].finger;
  const jaw: Link = {
    name: jawName, parent: -1, joint: "fixed", at: [0, 0, 0],
    parts: [{ s: "ball", d: [.010, .010, .010], p: [0, 0, 0], m: "rubber" }],
  };
  world2.registerAgent(vesselAgentDef("pasta-filler", [0, 0, 0], [{ kind: "sphere", c: [0, 0, 0], r: .012 }]));
  world2.detachVessel("pasta-filler", at(0));
  const knob = new Group(), anchorNode = new Group();
  anchorNode.name = "control_touch";
  knob.add(anchorNode);

  const visuals = new Map<string, { archetypeId: string; posed: Array<{ link: Link }> }>();
  const fleet = { visuals, saveWorkGrip: () => ({ hand: 0, activeMask: 1 }) };
  const enforceAll = new GraspContacts(world2, { enforce: () => true });
  expect(enforceAll.measure("pasta-filler", knob)).toEqual([0]);

  // Start worker "bot-1" as quad-arm (2 mm give on arm.pad.fixed).
  visuals.set("bot-1", { archetypeId: "quad-arm", posed: [{ link: quadPad }] });
  world2.registerAgent({ id: "bot-1", kind: "robot", links: [{ id: quadPadName, shapes: bodyLinkShapes(quadPad) }] });
  enforceAll.update(new Map([["bot-1", "pasta-filler"]]), new Map(), fleet);
  // 1.5 mm penetration is allowed for quad-arm (2 mm give).
  const quadStep = world2.resolve([{
    id: "bot-1",
    root: { from: at(0), to: at(0) },
    links: { [quadPadName]: { from: at(.024), to: at(.0205) } },
  }]).agents.get("bot-1")!;
  expect(quadStep.fraction).toBe(1);

  // Swap "bot-1" in place to mobile-manipulator (1 mm give on MOBILE_JAWS[0].finger); same worker, prop, handles, side=undefined.
  visuals.set("bot-1", { archetypeId: "mobile-manipulator", posed: [{ link: jaw }] });
  world2.registerAgent({ id: "bot-1", kind: "robot", links: [{ id: jawName, shapes: bodyLinkShapes(jaw) }] });
  enforceAll.update(new Map([["bot-1", "pasta-filler"]]), new Map(), fleet);
  // 0.5 mm penetration is allowed under mobile-manipulator's 1 mm cap...
  const mmAllowed = world2.resolve([{
    id: "bot-1",
    root: { from: at(0), to: at(0) },
    links: { [jawName]: { from: at(.024), to: at(.0215) } },
  }]).agents.get("bot-1")!;
  expect(mmAllowed.fraction).toBe(1);
  // ...but 1.5 mm penetration MUST now be blocked by the 1 mm mobile-manipulator cap (not left at quad-arm's 2 mm).
  const mmBlocked = world2.resolve([{
    id: "bot-1",
    root: { from: at(0), to: at(0) },
    links: { [jawName]: { from: at(.024), to: at(.0205) } },
  }]).agents.get("bot-1")!;
  expect(mmBlocked.fraction).toBeLessThan(1);
});
