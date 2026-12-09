import { beforeAll, expect, test } from "bun:test";
import { Group, Scene } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest, qAngle, type StaffMotionProposal } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles, type RobotPacket } from "./kitchen/lie_fleet";
import { ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { mealStations } from "./kitchen/meal_service";
import type { FloorPoint } from "./kitchen/meal_service";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealTraffic, type TrafficBlocker } from "./kitchen/meal_traffic";
import { interpolatePose, solidGap, staffAgentDef, staffProposal, type ContactPoint, type LinkMotion, type RigidPose, type SolidShape } from "./kitchen/spatial_contacts";
import type { WorkGripSnapshot } from "./kitchen/work_grip";

interface RecordedHold {
  floor: Pick<RobotPacket, "pose_blender_m" | "joints"> & { payload: NonNullable<RobotPacket["payload"]> };
  workGrip: Omit<WorkGripSnapshot, "rig">;
  chefRoot: LinkMotion;
  body: LinkMotion;
  load: LinkMotion;
  sidestep: {
    time:number;
    tracks: Record<string, MealTraffic["tracks"] extends Map<string, infer T> ? T : never>;
    stationed: {id:string;footprint:FloorPoint[]}[];
    contact:ContactPoint;
    thumb:SolidShape;
    hand:LinkMotion;
    torso:SolidShape;
    body:LinkMotion;
  };
}

// Raw-storage mixed shift at t1491.65625, with 1.790408 kg of cooked pasta in the hotel.
// The range, robot motors, left-hand pinch, and P95 walk all ran at 32 Hz.
const recorded: RecordedHold = await Bun.file(new URL("./kitchen/testdata/hot-hotel-p95-32hz.json", import.meta.url)).json();
const base = new URL("../static/kitchen/", import.meta.url);
const asset = (name: string) => Bun.file(new URL(name, base));
const manifest = await asset("assets/commissary_catering_3200.scene3d.v1.json").json();
const site = manifestFromKitchenFiles(await asset("assets/commissary_catering_3200.site_metadata.json").json(), manifest);
const rigs = parseStaffManifest(await asset("staff/staff_rig_manifest.json").json());
const loader = new GLTFLoader();
const props = await MealProps.load(mealStations(manifest.fixtures), async id =>
  (await loader.parseAsync(await asset("meal/" + id + ".glb").arrayBuffer(), "")).scene);
const idle = {source:"idle", frame_seq:0, latency_ms:0, collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0};
const cookId = "chef-line", robotId = "optimus-01", panId = "pasta-pan", dt = 1 / 32;

beforeAll(async () => { expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined(); });

test.each(["none", "another cook", "departing cook", "cook moving into the steel"] as const)(
  "the stopped loaded Optimus yields only to an admissible step (%s)", mode => {
    const fleet = new CommissaryFleetController(site, "service");
    fleet.startServiceShift("hybrid");
    const robot = fleet.robots.find(r => r.id === robotId)!;
    fleet.robots = [robot];
    const p = recorded.floor.pose_blender_m;
    robot.pose = {t:[p.x,p.y,p.z], q:p.quat_xyzw};
    robot.yaw_rad = p.yaw;
    robot.pitch_rad = p.pitch;
    robot.roll_rad = p.roll;
    robot.linear_vel_mps = [0,0,0];
    robot.angular_vel_rps = [0,0,0];
    robot.joints = structuredClone(recorded.floor.joints);
    const payload = recorded.floor.payload;
    fleet.setPayload(robotId, payload.mass_kg, payload.offset_body_m);
    fleet.setTaskPath(robotId, [[p.x,p.y,0]], "Wait for the line cook", {yaw:p.yaw, toleranceM:.025});

    const cad = new KitchenCadFleet(), scene = new Scene(), contacts = new ServiceContacts(new Group());
    const pan = props.cargo.get(panId)!.clone(true), start = recorded.load.from;
    pan.position.set(start.p[0], start.p[2], -start.p[1]);
    pan.quaternion.set(start.q[0], start.q[2], -start.q[1], start.q[3]);
    scene.add(cad.group, pan);
    scene.updateMatrixWorld(true);
    const held = [{id:panId, mesh:pan, holder:robotId}];

    const crew = new KitchenStaffCrew(rigs);
    const root = recorded.chefRoot.from;
    const origin = {x:root.p[0], y:root.p[1], yaw:2*Math.atan2(root.q[2],root.q[3])};
    const dx = recorded.body.to.p[0] - recorded.body.from.p[0], dy = recorded.body.to.p[1] - recorded.body.from.p[1];
    const distance = (mode === "cook moving into the steel" ? -.6 : .6) / Math.hypot(dx,dy);
    crew.dispatch({staff_id:cookId, seq:1, at:origin, preset:"p95", activity:"walk", walk_facing_rad:origin.yaw,
      goal:{x:origin.x+distance*dx, y:origin.y+distance*dy, yaw:origin.yaw}});
    const stride = crew.propose(dt);

    fleet.setMotionAcceptance((from, to) => {
      const accepted = contacts.resolve(cad, from, to, stride, frame => {
        cad.sync(frame.robots, robotId, null, false);
        cad.restoreWorkGrip(robotId, {...cad.saveWorkGrip(robotId)!, ...recorded.workGrip});
      }, held, new Map([[robotId,panId]]), dt, [], undefined, {
        pose:(id,fraction) => crew.previewFraction(id,fraction), physical:() => held,
        waitingForPeer:mode === "none" ? undefined : () => mode === "another cook" ? "chef-prep" : cookId,
      });
      const panRail = contacts.world.agentSolids(panId).find(s => s.shape === 8)!.solid;
      const torso = contacts.world.agentSolids(cookId).find(s => s.link === "torso_lower")!.solid;
      const startingGap = solidGap(panRail, start, torso, recorded.body.from).gap;
      const originalTarget = solidGap(panRail, recorded.load.to, torso, recorded.body.to).gap;
      const cook = contacts.last!.agents.get(cookId)!;
      const storedPan = contacts.world.committedPose(panId)!.root;
      const gap = solidGap(panRail, storedPan, torso, cook.links.torso_lower!).gap;
      const stop = contacts.last!.agents.get(robotId)!.contacts.find(c => c.a.agent === panId && c.b.agent === cookId);
      expect(startingGap).toBeCloseTo(.00045794771, 7);
      expect(originalTarget).toBeLessThan(-.017);
      expect(stop).toMatchObject({a:{link:"body",shape:8}, b:{link:"torso_lower",shape:0}, toi:0});
      expect(accepted.get(robotId)).toBe(0);
      expect(Math.hypot(...storedPan.p.map((v,i) => v - start.p[i]!))).toBeLessThan(1e-10);
      expect(Math.abs(storedPan.q.reduce((dot,v,i) => dot + v*start.q[i]!,0))).toBeGreaterThan(1-1e-12);
      if (mode === "departing cook") {
        expect(accepted.get(cookId)).toBe(1);
        expect(gap).toBeCloseTo(.00202044771, 7);
      } else {
        expect(accepted.get(cookId)).toBe(0);
        expect(gap).toBeCloseTo(startingGap, 7);
      }
      return accepted;
    });
    fleet.step(dt, idle);
  },
);

test("the line cook redirects the blocked sidestep away from the open right thumb", () => {
  const capture = recorded.sidestep;
  const walk = new KitchenWalkMap(site.room_width_m, site.room_depth_m, site.service_static_aabbs ?? site.static_aabbs, .30, 1.85);
  const traffic = new MealTraffic(walk, site.room_width_m, site.room_depth_m, {yieldObstacles:() => capture.stationed});
  traffic["time"] = capture.time;
  for (const [id, observed] of Object.entries(capture.tracks)) {
    const track = structuredClone(observed);
    // A never-used cooldown is -Infinity in memory and null in the recorded JSON.
    track.fixedUntil ??= -Infinity;
    traffic["tracks"].set(id, track);
  }
  const agents = Object.values(capture.tracks).map(t => t.agent);
  const normal = capture.contact.normal, length = Math.hypot(normal[0],normal[1]);
  const away: FloorPoint = [normal[0]/length, normal[1]/length];
  const blocked = new Map<string,TrafficBlocker>([
    [robotId, {fraction:0, agents:[cookId], away:{[cookId]:away}}],
    [cookId, {fraction:0, agents:[robotId], away:{[robotId]:[-away[0],-away[1]]}}],
  ]);
  const current = capture.tracks[cookId]!, at = current.agent.position, old = current.plan!.route[current.cursor]!;
  // Sweep the same measured 12.5 mm of torso travel and the actual relaxing thumb.
  const distance = Math.hypot(...capture.body.to.p.map((p,i) => p-capture.body.from.p[i]!));
  const clearance = (goal:FloorPoint) => {
    const dx = goal[0]-at[0], dy = goal[1]-at[1], scale = distance/Math.hypot(dx,dy);
    const body = structuredClone(capture.body.from);
    body.p[0] += dx*scale;
    body.p[1] += dy*scale;
    return solidGap(capture.thumb, capture.hand.to, capture.torso, body).gap;
  };
  expect(clearance(old)).toBeLessThan(-.0008);
  let next = traffic.current(cookId)!;
  for (let i = 0; i < 12 && next.revision === current.revision; i++) {
    traffic.observe(.1875, agents, blocked);
    next = traffic.current(cookId)!;
  }
  expect(next.revision).toBeGreaterThan(current.revision);
  expect(next).toMatchObject({state:"make-way", waitFor:robotId, facing:current.agent.yaw});
  expect(traffic.current(robotId)).toMatchObject({state:"hold", waitFor:cookId});
  expect(walk.clear(at,next.route[0]!)).toBe(true);
  expect(clearance(next.route[0]!)).toBeGreaterThan(capture.contact.gap_m);
});

type CookMember = KitchenStaffCrew["members"] extends Map<string, infer M> ? M : never;
interface RecordedStride {
  time: number;
  pan: RigidPose;
  member: Pick<CookMember, "dispatch" | "state" | "plan" | "waypoints">;
  from: Pick<CookMember["solved"], "volumes" | "sockets" | "handPoses">;
}

// The 32 Hz cold kitchen had a loaded hotel and a P95 cook walking to the broth kettle.
// The previous arm angles, planted foot and in-flight swing come from the stopped step at t1580.
const stride: RecordedStride = await Bun.file(new URL("./kitchen/testdata/hot-hotel-line-cook-stride.json", import.meta.url)).json();

test.each([30, 32])("the cook can walk clear of the hot hotel with the obstructed forearm steady at %i Hz", hz => {
  const crew = new KitchenStaffCrew(rigs);
  const {dispatch, state} = stride.member;
  crew.dispatch({...dispatch, seq:1, at:state.root, preset:"p95"});
  const member = crew["members"].get(cookId)!;
  Object.assign(member, structuredClone(stride.member));
  Object.assign(member.solved, structuredClone(stride.from));
  const steel = visibleSolids(props.cargo.get(panId)!)[8]!;
  const sleeve = staffAgentDef(cookId, member.solved.volumes).links.find(l => l.id === "forearm_L")!.shapes[0]!;
  const motion = (proposal: StaffMotionProposal) => staffProposal(proposal).links.forearm_L!;
  const clearance = (pose: RigidPose) => solidGap(steel, stride.pan, sleeve, pose).gap;

  const original = motion(crew.propose(1/hz)[0]!);
  const initial = clearance(original.from);
  expect(initial).toBeCloseTo(.0005986513, 7);
  expect(clearance(original.to)).toBeLessThan(-.015);
  expect(clearance(motion(crew.steadyFreeArm(cookId, "R")).to)).toBeLessThan(-.015);
  const braced = motion(crew.steadyFreeArm(cookId, "L"));
  expect(clearance(braced.to)).toBeGreaterThan(.0075);
  if (hz === 32) {
    expect(clearance(braced.to)).toBeCloseTo(.00777646046, 7);
    expect(clearance(original.to)).toBeCloseTo(-.0167583702, 7);
  }
  for (const f of [.25, .5, .75]) {
    expect(clearance(motion(crew.previewFraction(cookId, f)).to)).toBeGreaterThan(initial);
  }
  crew.commitFraction(cookId, 1);
  for (const joint of ["upper_arm_L", "forearm_L", "hand_L"]) {
    const i = member.rig.boneIndex.get(joint)!;
    expect(qAngle(member.state.prevLocal![i]!, state.prevLocal![i]!)).toBeLessThan(1e-6);
  }
  expect(member.solved.audit.stance_skate_m).toBeLessThan(.001);
  expect(member.solved.audit.rom_violations).toEqual([]);

  let bracedSteps = 1, freeSteps = 0, peakSocketSpeed = 0;
  for (let tick = 1; tick < 64; tick++) {
    let proposal = crew.propose(1/hz)[0]!;
    let step = motion(proposal);
    const start = clearance(step.from);
    if (clearance(step.to) < .0015) {
      proposal = crew.steadyFreeArm(cookId, "L");
      step = motion(proposal);
      bracedSteps++;
    } else freeSteps++;
    const hand0 = proposal.sockets_from.grip_L, hand1 = proposal.sockets_to.grip_L;
    // The cook holds their facing. Subtract their root translation to measure the hand's actual swing.
    peakSocketSpeed = Math.max(peakSocketSpeed, hz*Math.hypot(
      hand1[0]-hand0[0]-(proposal.to.x-proposal.from.x),
      hand1[1]-hand0[1]-(proposal.to.y-proposal.from.y), hand1[2]-hand0[2]));
    let least = Infinity;
    for (let sample = 0; sample <= 32; sample++) {
      least = Math.min(least, clearance(interpolatePose(step, sample/32)));
    }
    expect(least).toBeGreaterThanOrEqual(Math.min(start, .0015) - 1e-8);
    crew.commitFraction(cookId, 1);
  }
  expect(bracedSteps).toBeLessThan(12);
  expect(freeSteps).toBeGreaterThan(50);
  expect(peakSocketSpeed).toBeLessThan(2.501);
  expect(Math.hypot(member.state.root.x-state.root.x, member.state.root.y-state.root.y)).toBeGreaterThan(.23);
  const final = crew.propose(1/hz)[0]!;
  expect(clearance(motion(final).from)).toBeGreaterThan(.22);
});
