import { beforeAll, expect, test } from "bun:test";
import { type Group, Scene } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles, type FleetPacket } from "./kitchen/lie_fleet";
import { fittedStaffRetreatClear, ServiceContacts, type MovingFixtures } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type FloorPoint } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import {
  MealTraffic,
  solidsFootprint,
  staffTrafficAgent,
  TRAFFIC_STALL_S,
  trafficBlockers,
  trafficDispatch,
  type TrafficAgent,
  type TrafficBlocker,
} from "./kitchen/meal_traffic";
import { solidGap, staffProposal, type Vec3 } from "./kitchen/spatial_contacts";
import type { WorkGripSnapshot } from "./kitchen/work_grip";

const base = new URL("../static/kitchen/", import.meta.url);
const readKitchen = (name: string) => Bun.file(new URL(name, base));
const loader = new GLTFLoader();
const manifest = await readKitchen("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await readKitchen("assets/commissary_catering_3200.site_metadata.json").json();
const site = manifestFromKitchenFiles(metadata, manifest);
const walk = new KitchenWalkMap(site.room_width_m, site.room_depth_m, site.service_static_aabbs ?? site.static_aabbs, 0.30, 1.85);
const rigs = parseStaffManifest(await readKitchen("staff/staff_rig_manifest.json").json());
const recorded = await Bun.file(new URL("./kitchen/testdata/recorded-thumb-thigh.json", import.meta.url)).json();

const idleInput = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
const cookId = "chef-line", robotId = "optimus-01";

let sharedModel: Awaited<ReturnType<GLTFLoader["parseAsync"]>>["scene"];
let sharedMovers: MovingFixtures;
let sharedEquipment: Group;

beforeAll(async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const model = (await loader.parseAsync(await readKitchen("assets/commissary_catering_3200.glb").arrayBuffer(), "")).scene;
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", base).href);
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", base).href);
  const hardware = await loader.parseAsync(await readKitchen("fixtures/equipment_contacts.glb").arrayBuffer(), "");
  installEquipmentContacts(model, manifest, hardware.scene);
  const scene = new Scene();
  scene.add(model);
  const movers = createKitchenMovers(model, manifest);
  scene.add(movers.rack);
  const room = manifest.room_shell;
  const equipment = addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m);
  sharedModel = model;
  sharedMovers = movers;
  sharedEquipment = equipment;
});

function buildAgents(contacts: ServiceContacts, crew: KitchenStaffCrew, packet: FleetPacket): TrafficAgent[] {
  const frame = crew.frames()[0]!;
  const rPkt = packet.robots[0]!;
  const robSolids = contacts.world.agentSolids(robotId).map(({ link, solid }) => ({
    shape: solid,
    pose: contacts.world.committedPose(robotId)!.links[link]!,
  }));
  return [
    staffTrafficAgent(frame, "crossing"),
    {
      id: robotId,
      kind: "robot",
      position: [rPkt.pose_blender_m.x, rPkt.pose_blender_m.y],
      yaw: rPkt.pose_blender_m.yaw,
      footprint: solidsFootprint(robSolids),
      activity: "idle",
      carrying_kg: 0,
    },
  ];
}

function alignRobotPairToGap(
  contacts: ServiceContacts,
  cad: KitchenCadFleet,
  crew: KitchenStaffCrew,
  ctrl: CommissaryFleetController,
  grip: Omit<WorkGripSnapshot, "rig">,
  robotLink: string,
  robotShape: number,
  cookLink: string,
  cookShape: number,
  targetGapM: number,
  dt: number,
) {
  const rObj = ctrl.robots[0]!;
  const sync = (p: FleetPacket) => {
    cad.sync(p.robots, robotId, null, false);
    cad.restoreWorkGrip(robotId, { ...cad.saveWorkGrip(robotId)!, ...grip });
  };
  contacts.resolve(cad, ctrl.snapshot(), ctrl.snapshot(), crew.propose(dt), sync, [], new Map(), dt, []);
  const robSolid = contacts.world.agentSolids(robotId).find(s => s.link === robotLink && s.shape === robotShape)!.solid;
  const cookSolid = contacts.world.agentSolids(cookId).find(s => s.link === cookLink && s.shape === cookShape)!.solid;
  const cookPose = contacts.world.committedPose(cookId)!.links[cookLink]!;
  for (let it = 0; it < 12; it++) {
    const lp = contacts.world.committedPose(robotId)!.links[robotLink]!;
    const g = solidGap(robSolid, lp, cookSolid, cookPose);
    const n2 = Math.hypot(g.n[0], g.n[1]);
    if (n2 < 1e-6) break;
    const shift = (targetGapM - g.gap) / (n2 * n2);
    rObj.pose.t[0] += g.n[0] * shift;
    rObj.pose.t[1] += g.n[1] * shift;
    contacts.resolve(cad, ctrl.snapshot(), ctrl.snapshot(), crew.propose(dt), sync, [], new Map(), dt, []);
  }
  return { robSolid, cookSolid, sync };
}

test("retained tick 10320 inward left thumb/torso command clips before -11.71 mm and opens on outward withdrawal at 30 and 32 Hz (uq8xi)", () => {
  const cap = recorded.tick10320;
  for (const hz of [30, 32]) {
    const dt = 1 / hz;
    const contacts = new ServiceContacts(sharedModel, sharedMovers, sharedEquipment, manifest.fixtures);
    const cad = new KitchenCadFleet();
    const crew = new KitchenStaffCrew(rigs);
    const fleet = new CommissaryFleetController(site, "service").snapshot();
    crew.dispatch({ ...cap.cook.dispatch, at: cap.cook.state.root, preset: "p95" });
    Object.assign(crew["members"].get(cookId)!, structuredClone(cap.cook));
    const from: FleetPacket = { ...fleet, robots: [cap.robot.from], focal_robot: robotId };
    const to: FleetPacket = { ...fleet, robots: [cap.robot.to], focal_robot: robotId };
    const pose = (pkt: FleetPacket, advance: boolean) => {
      cad.sync(pkt.robots, robotId, null, false);
      const grip = pkt === from ? cap.robot.startGrip : cap.robot.endGrip;
      if (grip) cad.restoreWorkGrip(robotId, { ...cad.saveWorkGrip(robotId)!, ...grip });
      if (advance) cad.group.updateMatrixWorld(true);
    };
    const refit = { pose: (id: string, f: number) => crew.previewFraction(id, f), physical: () => [] };

    // Measure unconstrained start and requested inward endpoint directly on the CAD solids.
    const prop = crew.propose(1 / 30);
    const accepted = contacts.resolve(cad, from, to, prop, pose, [], new Map(), 1 / 30, [], undefined, refit);
    const thumbSolid = contacts.world.agentSolids(robotId).find(s => s.link === "left.hand.thumb.ip" && s.shape === 0)!.solid;
    const torsoSolid = contacts.world.agentSolids(cookId).find(s => s.link === "torso_lower" && s.shape === 0)!.solid;

    pose(from, false);
    const fromThumb = contacts["robots"](cad, from, new Map()).get(robotId)!.links["left.hand.thumb.ip"]!;
    pose(to, true);
    const toThumb = contacts["robots"](cad, to, new Map()).get(robotId)!.links["left.hand.thumb.ip"]!;
    const cookTorsoMotion = staffProposal(prop[0]!).links.torso_lower!;
    const startGap = solidGap(thumbSolid, fromThumb, torsoSolid, cookTorsoMotion.from).gap;
    const unconstrainedEndGap = solidGap(thumbSolid, toThumb, torsoSolid, cookTorsoMotion.to).gap;
    const committedGap = solidGap(
      thumbSolid,
      contacts.world.committedPose(robotId)!.links["left.hand.thumb.ip"]!,
      torsoSolid,
      contacts.world.committedPose(cookId)!.links["torso_lower"]!,
    ).gap;

    // Preserved tick 10320 inward command (+1.578 mm -> -11.710 mm) MUST be clipped positive (~+1.203 mm).
    expect(startGap).toBeCloseTo(0.00157798, 5);
    expect(unconstrainedEndGap).toBeLessThan(-0.0115);
    expect(accepted.get(robotId)!).toBeLessThan(0.05);
    expect(accepted.get(cookId)!).toBeLessThan(0.05);
    expect(committedGap).toBeGreaterThan(0.0011);
    expect(contacts.last!.contacts.some(c =>
      c.a.agent === robotId && c.a.link === "left.hand.thumb.ip" && c.a.shape === 0 &&
      c.b.agent === cookId && c.b.link === "torso_lower" && c.b.shape === 0)).toBe(true);

    // Reversed/inward step toward Optimus is refused; outward withdrawal clears to > 150 mm with 0 refusals.
    const n = cap.peerHit.normal as Vec3;
    const nLen = Math.hypot(n[0], n[1]);
    const at = cap.cook.state.root;
    const inwardGoal: FloorPoint = [at.x + 0.35 * (n[0] / nLen), at.y + 0.35 * (n[1] / nLen)];
    const outwardGoal: FloorPoint = [at.x - 0.35 * (n[0] / nLen), at.y - 0.35 * (n[1] / nLen)];
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, inwardGoal, at.yaw, dt)).toBe(false);
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, outwardGoal, at.yaw, dt)).toBe(true);

    const committedThumbPose = contacts.world.committedPose(robotId)!.links["left.hand.thumb.ip"]!;
    crew.commitFraction(cookId, accepted.get(cookId)!);
    crew.dispatch({
      staff_id: cookId,
      seq: cap.cook.dispatch.seq + 1,
      preset: "p95",
      activity: "walk",
      goal: { x: outwardGoal[0], y: outwardGoal[1], yaw: at.yaw },
      via: [],
      walk_facing_rad: at.yaw,
    });
    let remaining = Infinity, minGap = committedGap;
    for (let step = 0; step < 3 * hz && remaining > 0.06; step++) {
      const p = crew.propose(dt)[0]!;
      const proposal = staffProposal(p);
      if (p.hands) {
        for (const [name, poseH] of Object.entries(p.hands.to)) {
          proposal.links[name] = { from: p.hands.from[name] ?? poseH, to: poseH };
        }
      }
      const res = contacts.world.resolve([proposal]);
      expect(res.agents.get(cookId)!.fraction).toBe(1);
      crew.commitFraction(cookId, 1);
      const stepGap = solidGap(
        thumbSolid,
        committedThumbPose,
        torsoSolid,
        contacts.world.committedPose(cookId)!.links["torso_lower"]!,
      ).gap;
      minGap = Math.min(minGap, stepGap);
      expect(stepGap).toBeGreaterThan(committedGap);
      const f = crew.frames()[0]!.root;
      remaining = Math.hypot(f.x - outwardGoal[0], f.y - outwardGoal[1]);
    }
    expect(remaining).toBeLessThanOrEqual(0.06);
    expect(minGap).toBeGreaterThanOrEqual(committedGap);
    const finalGap = solidGap(
      thumbSolid,
      committedThumbPose,
      torsoSolid,
      contacts.world.committedPose(cookId)!.links["torso_lower"]!,
    ).gap;
    expect(finalGap).toBeGreaterThan(0.15);
  }
}, 60000);

test("stopped idle Optimus left thumb vs P95 thigh_L (6.17 nm) separates cleanly via braced fitted retreat at 30 and 32 Hz and resumes board travel (uq8xi)", () => {
  const w = recorded.thumbThigh;
  const grip = recorded.tick10320.robot.startGrip;

  for (const hz of [30, 32]) {
    const dt = 1 / hz;
    const contacts = new ServiceContacts(sharedModel, sharedMovers, sharedEquipment, manifest.fixtures);
    const cad = new KitchenCadFleet();
    const crew = new KitchenStaffCrew(rigs);
    const ctrl = new CommissaryFleetController(site, "service");
    ctrl.startServiceShift("hybrid");
    const rObj = ctrl.robots.find(r => r.id === robotId)!;
    ctrl.robots = [rObj];
    rObj.pose = { t: [w.robotInit.x, w.robotInit.y, 0], q: [0, 0, Math.sin(w.robotInit.yaw / 2), Math.cos(w.robotInit.yaw / 2)] };
    rObj.yaw_rad = w.robotInit.yaw;
    rObj.linear_vel_mps = [0, 0, 0];
    rObj.angular_vel_rps = [0, 0, 0];
    crew.dispatch({ staff_id: cookId, seq: 1, at: w.cookPos, preset: "p95", activity: "walk", goal: w.cookPos });

    const { robSolid, cookSolid, sync } = alignRobotPairToGap(
      contacts, cad, crew, ctrl, grip,
      w.robotLink, w.robotShape, w.cookLink, w.cookShape, w.archivedGapM, dt,
    );
    const thumbPose0 = contacts.world.committedPose(robotId)!.links[w.robotLink]!;
    const thighPose0 = contacts.world.committedPose(cookId)!.links[w.cookLink]!;
    const g0 = solidGap(robSolid, thumbPose0, cookSolid, thighPose0);

    // Preserved archived signed gap (~6.17 nm), matching outward normal, zero overlap across all 161 robot + 45 cook solids.
    expect(g0.gap).toBeGreaterThan(0);
    expect(g0.gap).toBeLessThan(1e-7);
    expect(Math.abs(g0.gap - w.archivedGapM)).toBeLessThan(1e-8);
    const nDot = g0.n[0] * w.archivedNormal[0] + g0.n[1] * w.archivedNormal[1] + g0.n[2] * w.archivedNormal[2];
    expect(nDot).toBeGreaterThan(0.99);
    const allPeerGaps = contacts.world.gapsBetween({ agent: robotId }, { agent: cookId }, 0.05);
    expect(allPeerGaps.length).toBeGreaterThan(0);
    expect(Math.min(...allPeerGaps.map(x => x.gap_m))).toBeGreaterThan(0);

    const nLen = Math.hypot(g0.n[0], g0.n[1]);
    const cookAway: FloorPoint = [-g0.n[0] / nLen, -g0.n[1] / nLen];
    const normalAngle = Math.atan2(cookAway[1], cookAway[0]);

    // Negative controls:
    // (a) Reversed/inward step toward Optimus is refused both unbraced and braced.
    const inwardGoal: FloorPoint = [w.cookPos.x - 0.35 * cookAway[0], w.cookPos.y - 0.35 * cookAway[1]];
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, inwardGoal, w.cookPos.yaw, dt)).toBe(false);
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, inwardGoal, w.cookPos.yaw, dt, undefined, "L")).toBe(false);
    // (b) Pure-normal step (deg=0) drives thigh_L into left.hand.thumb.ip#2 and is refused.
    const pureNormalGoal: FloorPoint = [w.cookPos.x + 0.35 * cookAway[0], w.cookPos.y + 0.35 * cookAway[1]];
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, pureNormalGoal, w.cookPos.yaw, dt)).toBe(false);
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, pureNormalGoal, w.cookPos.yaw, dt, undefined, "L")).toBe(false);
    // (c) Unbraced oblique step (+30 deg) swings free left hand (thumb_03_L) into left.wrist.yaw and is refused,
    //     while holding the near-side free arm steady (braceArm="L") clears 100% through arrival.
    const obliqueGoal: FloorPoint = [
      w.cookPos.x + 0.35 * Math.cos(normalAngle + Math.PI / 6),
      w.cookPos.y + 0.35 * Math.sin(normalAngle + Math.PI / 6),
    ];
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, obliqueGoal, w.cookPos.yaw, dt)).toBe(false);
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, obliqueGoal, w.cookPos.yaw, dt, undefined, "L")).toBe(true);

    // (d) Neighboring fixture blocking the oblique corridor causes fittedStaffRetreatClear to reject it.
    contacts.world.addFixture("tmp_blocking_counter", [{ shape: { kind: "box", c: [obliqueGoal[0], obliqueGoal[1], 0.65], half: [0.30, 0.12, 0.65] } }]);
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, obliqueGoal, w.cookPos.yaw, dt, undefined, "L")).toBe(false);
    contacts.world.removeFixture("tmp_blocking_counter");

    // Live coupled MealTraffic + ServiceContacts + CommissaryFleetController separation from the archived
    // yield/hold deadlock: verify braced make-way dispatch, stationary robot hold, 0 refusals, >150 mm clearance,
    // and resumed board travel once Optimus clears.
    const traffic = new MealTraffic(walk, site.room_width_m, site.room_depth_m, {
      admitStaffRetreat: (id, _peer, goal, facing, braceArm) =>
        fittedStaffRetreatClear(contacts.world, crew, id, goal, facing, dt, undefined, braceArm),
    });
    const snap0 = ctrl.snapshot();
    const agents0 = buildAgents(contacts, crew, snap0);
    traffic.observe(0, agents0);
    traffic.plan(cookId, [w.cookPos.x, w.cookPos.y], w.cookGoal as FloorPoint, Math.PI / 2);
    traffic.plan(robotId, [rObj.pose.t[0], rObj.pose.t[1]], [6.2, 3.55]);
    traffic["setPlan"](traffic["tracks"].get(cookId)!, "yield", [pureNormalGoal], robotId, "step back from optimus-01", w.cookPos.yaw);
    traffic["setPlan"](traffic["tracks"].get(robotId)!, "hold", [[rObj.pose.t[0], rObj.pose.t[1]]], cookId, "chef-line giving way");

    // (e) Non-stationary robot in traffic refuses the stopped-robot upgrade.
    const movingBlocker = new Map<string, TrafficBlocker>([
      [cookId, { fraction: 0, agents: [robotId], away: { [robotId]: cookAway } }],
      [robotId, { fraction: 0, agents: [cookId], away: { [cookId]: [-cookAway[0], -cookAway[1]] } }],
    ]);
    const movingTraffic = new MealTraffic(walk, site.room_width_m, site.room_depth_m, {
      admitStaffRetreat: (id, _peer, goal, facing, braceArm) =>
        fittedStaffRetreatClear(contacts.world, crew, id, goal, facing, dt, undefined, braceArm),
    });
    movingTraffic.observe(0, structuredClone(agents0));
    movingTraffic.plan(cookId, [w.cookPos.x, w.cookPos.y], w.cookGoal as FloorPoint, Math.PI / 2);
    movingTraffic.plan(robotId, [rObj.pose.t[0], rObj.pose.t[1]], [6.2, 3.55]);
    movingTraffic["setPlan"](movingTraffic["tracks"].get(cookId)!, "yield", [pureNormalGoal], robotId, "step back from optimus-01", w.cookPos.yaw);
    movingTraffic["setPlan"](movingTraffic["tracks"].get(robotId)!, "hold", [[rObj.pose.t[0], rObj.pose.t[1]]], cookId, "chef-line giving way");
    movingTraffic.observe(dt, agents0.map(a =>
      a.id === robotId ? { ...structuredClone(a), position: [a.position[0] + 0.02, a.position[1]] as FloorPoint } : structuredClone(a)), movingBlocker);
    expect(movingTraffic.current(cookId)!.state).toBe("yield");

    // Trigger real contact block on tick 0 (pure-normal yield hits left.hand.thumb.ip#2 vs thigh_L#0).
    let cookRev = -1, robRev = -1, seq = 1;
    let pending = [] as ReturnType<KitchenStaffCrew["propose"]>;
    const startRobRoot = structuredClone(rObj.pose);
    const refit = {
      pose: (id: string, f: number) => crew.previewFraction(id, f),
      physical: () => [],
      waitingForPeer: (id: string) => {
        const pl = traffic.current(id);
        if (pl?.state !== "hold" || !traffic.waitingForSeparation(id)) return;
        return pl.waitFor ?? undefined;
      },
    };
    ctrl.setMotionAcceptance((from, to) => {
      const acc = contacts.resolve(cad, from, to, pending, (pkt, adv) => {
        sync(pkt);
        if (adv && !traffic.waitingForSeparation(robotId) && traffic.current(robotId)?.facing === undefined) {
          cad.setWorkTarget(robotId, null, 0.024, dt, undefined, { returnToGait: true });
        }
      }, [], new Map(), dt, [], undefined, refit);
      for (const prop of pending) crew.commitFraction(prop.staff_id, acc.get(prop.staff_id) ?? 0);
      return acc;
    });

    const applyPlans = (pkt: FleetPacket) => {
      const cp = traffic.current(cookId)!, rp = traffic.current(robotId)!;
      const cf = crew.frames()[0]!;
      if (cp.revision !== cookRev) {
        cookRev = cp.revision;
        const d = trafficDispatch(cp, [cf.root.x, cf.root.y]);
        crew.dispatch({
          staff_id: cookId, seq: ++seq, preset: "p95", activity: "walk",
          goal: { x: d.stand[0], y: d.stand[1], yaw: d.facing ?? d.yaw },
          via: d.via.map(([x, y]) => ({ x, y })),
          walk_facing_rad: d.facing,
        });
      }
      if (rp.revision !== robRev) {
        robRev = rp.revision;
        const rPkt = pkt.robots[0]!;
        if (rp.state === "hold" || rp.state === "blocked") {
          ctrl.setTaskPath(robotId, [[rPkt.pose_blender_m.x, rPkt.pose_blender_m.y, 0]], "hold", {
            yaw: rp.facing ?? rPkt.pose_blender_m.yaw, toleranceM: 0.025, faceDockOnApproach: rp.facing !== undefined,
          });
        } else {
          const d = trafficDispatch(rp, [rPkt.pose_blender_m.x, rPkt.pose_blender_m.y]);
          ctrl.setTaskPath(robotId, [...d.via, d.stand].map(([x, y]) => [x, y, 0]), rp.reason, {
            yaw: d.facing ?? d.yaw, toleranceM: d.facing !== undefined ? 0.025 : 0.14, faceDockOnApproach: d.facing !== undefined,
          });
        }
      }
    };

    // Tick 0: naive pure-normal yield stops at fraction 0 on left.hand.thumb.ip#2 vs thigh_L#0.
    applyPlans(ctrl.snapshot());
    pending = crew.propose(dt);
    ctrl.step(dt, idleInput);
    expect(contacts.last!.agents.get(cookId)!.fraction).toBe(0);
    expect(contacts.last!.contacts.some(c =>
      c.a.link === w.robotLink && c.a.shape === w.robotShape &&
      c.b.link === w.cookLink && c.b.shape === w.cookShape)).toBe(true);

    // Tick 1: MealTraffic upgrades cook to braced make-way ("L") and holds Optimus stationary.
    traffic.observe(dt, buildAgents(contacts, crew, ctrl.snapshot()), trafficBlockers(contacts.last));
    const upgraded = traffic.current(cookId)!;
    expect(upgraded).toMatchObject({ state: "make-way", waitFor: robotId, facing: w.cookPos.yaw, braceArm: "L" });
    expect(traffic.current(robotId)).toMatchObject({ state: "hold", waitFor: cookId, facing: w.robotInit.yaw });
    expect(traffic.waitingForSeparation(robotId)).toBe(true);
    const target = upgraded.route[0]!;

    let remaining = Infinity, minGap = g0.gap, finalGap = g0.gap;
    for (let step = 0; step < 3 * hz && remaining > 0.06; step++) {
      const pkt = ctrl.snapshot();
      if (step > 0) traffic.observe(dt, buildAgents(contacts, crew, pkt), trafficBlockers(contacts.last));
      applyPlans(pkt);
      pending = crew.propose(dt).map(s => {
        const pl = traffic.current(s.staff_id);
        return (pl?.state === "yield" || pl?.state === "make-way") && pl.facing !== undefined && pl.braceArm
          ? crew.steadyFreeArm(s.staff_id, pl.braceArm)
          : s;
      });
      if (step === 0) {
        // Non-stationary robot packet must still refuse the stopped-robot refit when robot sweeps into the cook.
        const savedCook = contacts.world.committedPose(cookId)!;
        const savedRob = contacts.world.committedPose(robotId)!;
        const movingFrom: FleetPacket = {
          ...pkt,
          robots: [{ ...pkt.robots[0]!, velocity: { linear_mps: [0.25, 0, 0] as Vec3, angular_rps: [0, 0, 0] as Vec3, speed_mps: 0.25 } }],
        };
        const movingTo: FleetPacket = {
          ...movingFrom,
          robots: [{
            ...movingFrom.robots[0]!,
            pose_blender_m: {
              ...movingFrom.robots[0]!.pose_blender_m,
              x: movingFrom.robots[0]!.pose_blender_m.x - 0.015 * g0.n[0],
              y: movingFrom.robots[0]!.pose_blender_m.y - 0.015 * g0.n[1],
            },
          }],
        };
        const movingAcc = contacts.resolve(cad, movingFrom, movingTo, pending, p => sync(p), [], new Map(), dt, [], undefined, refit);
        expect(movingAcc.get(cookId)!).toBeLessThan(1);
        contacts.world.setAgentPose(cookId, savedCook.root, savedCook.links);
        contacts.world.setAgentPose(robotId, savedRob.root, savedRob.links);
        sync(pkt);
      }
      ctrl.step(dt, idleInput);
      expect(contacts.last!.agents.get(cookId)!.fraction).toBe(1);
      // Optimus stays stationary throughout the cook's separation step.
      expect(Math.hypot(rObj.pose.t[0] - startRobRoot.t[0], rObj.pose.t[1] - startRobRoot.t[1])).toBeLessThan(1e-6);
      const cf = crew.frames()[0]!.root;
      finalGap = solidGap(
        robSolid,
        contacts.world.committedPose(robotId)!.links[w.robotLink]!,
        cookSolid,
        contacts.world.committedPose(cookId)!.links[w.cookLink]!,
      ).gap;
      minGap = Math.min(minGap, finalGap);
      expect(finalGap).toBeGreaterThan(g0.gap);
      remaining = Math.hypot(cf.x - target[0], cf.y - target[1]);
    }
    expect(remaining).toBeLessThanOrEqual(0.06);
    expect(minGap).toBeGreaterThanOrEqual(g0.gap);
    expect(finalGap).toBeGreaterThan(0.15);

    // Once Optimus moves south to its idle bay, MealTraffic releases chef-line to "go" toward the knife board.
    const arrivedFrame = crew.frames()[0]!;
    const clearRobAgent: TrafficAgent = {
      ...agents0.find(a => a.id === robotId)!,
      position: [6.2, 3.55],
      footprint: agents0.find(a => a.id === robotId)!.footprint.map(([px, py]) => [px + (6.2 - rObj.pose.t[0]), py + (3.55 - rObj.pose.t[1])]),
    };
    for (let k = 0; k < Math.ceil(1.0 * hz) && traffic.current(cookId)?.state !== "go"; k++) {
      traffic.observe(dt, [staffTrafficAgent(arrivedFrame, "crossing"), clearRobAgent]);
    }
    const resumed = traffic.current(cookId)!;
    expect(resumed.state).toBe("go");
    expect(resumed.goal).toEqual(w.cookGoal);

    // Advance chef-line freely along the resumed board route toward the knife.
    const boardRoute = trafficDispatch(resumed, [arrivedFrame.root.x, arrivedFrame.root.y]);
    crew.dispatch({
      staff_id: cookId, seq: ++seq, preset: "p95", activity: "walk",
      goal: { x: boardRoute.stand[0], y: boardRoute.stand[1], yaw: boardRoute.yaw },
      via: boardRoute.via.map(([x, y]) => ({ x, y })),
    });
    const distBefore = Math.hypot(arrivedFrame.root.x - w.cookGoal[0], arrivedFrame.root.y - w.cookGoal[1]);
    rObj.pose.t = [6.2, 3.55, 0];
    const clearPkt = ctrl.snapshot();
    for (let step = 0; step < Math.round(1.5 * hz); step++) {
      const p = crew.propose(dt);
      const r = contacts.resolve(cad, clearPkt, clearPkt, p, pkt => sync(pkt), [], new Map(), dt, [], undefined, refit);
      expect(r.get(cookId)).toBe(1);
      crew.commitFraction(cookId, 1);
    }
    const afterBoard = crew.frames()[0]!.root;
    expect(Math.hypot(afterBoard.x - w.cookGoal[0], afterBoard.y - w.cookGoal[1])).toBeLessThan(distBefore - 0.5);
  }
}, 90000);

test("stopped idle Optimus right thumb MCP vs P95 torso_lower (1.35 um) opens via dispatched withdrawal while inward motion stops at 30 and 32 Hz (uq8xi)", () => {
  const w = recorded.rightThumbTorso;
  for (const hz of [30, 32]) {
    const dt = 1 / hz;
    const contacts = new ServiceContacts(sharedModel, sharedMovers, sharedEquipment, manifest.fixtures);
    const cad = new KitchenCadFleet();
    const crew = new KitchenStaffCrew(rigs);
    const ctrl = new CommissaryFleetController(site, "service");
    ctrl.startServiceShift("hybrid");
    const rObj = ctrl.robots.find(r => r.id === robotId)!;
    ctrl.robots = [rObj];
    rObj.pose = { t: [w.robotInit.x, w.robotInit.y, 0], q: [0, 0, Math.sin(w.robotInit.yaw / 2), Math.cos(w.robotInit.yaw / 2)] };
    rObj.yaw_rad = w.robotInit.yaw;
    rObj.linear_vel_mps = [0, 0, 0];
    rObj.angular_vel_rps = [0, 0, 0];
    crew.dispatch({ staff_id: cookId, seq: 1, at: w.cookPos, preset: "p95", activity: "walk", goal: w.cookPos });

    const { robSolid, cookSolid, sync } = alignRobotPairToGap(
      contacts, cad, crew, ctrl, w.rightGrip,
      w.robotLink, w.robotShape, w.cookLink, w.cookShape, w.archivedGapM, dt,
    );
    const g0 = solidGap(
      robSolid,
      contacts.world.committedPose(robotId)!.links[w.robotLink]!,
      cookSolid,
      contacts.world.committedPose(cookId)!.links[w.cookLink]!,
    );
    expect(g0.gap).toBeCloseTo(w.archivedGapM, 7);
    expect(g0.n[0] * w.archivedNormal[0] + g0.n[1] * w.archivedNormal[1] + g0.n[2] * w.archivedNormal[2]).toBeGreaterThan(0.99);
    const allPeerGaps = contacts.world.gapsBetween({ agent: robotId }, { agent: cookId }, 0.05);
    expect(allPeerGaps.length).toBeGreaterThan(0);
    expect(Math.min(...allPeerGaps.map(x => x.gap_m))).toBeGreaterThan(0);

    const nLen = Math.hypot(g0.n[0], g0.n[1]);
    const cookAway: FloorPoint = [-g0.n[0] / nLen, -g0.n[1] / nLen];
    const inwardGoal: FloorPoint = [w.cookPos.x - 0.35 * cookAway[0], w.cookPos.y - 0.35 * cookAway[1]];
    expect(fittedStaffRetreatClear(contacts.world, crew, cookId, inwardGoal, w.cookPos.yaw, dt)).toBe(false);

    // Reproduce archived standing-cook hold / idle-robot make-way deadlock where cook has fraction 1 and robot has fraction 0.
    const traffic = new MealTraffic(walk, site.room_width_m, site.room_depth_m, {
      admitStaffRetreat: (id, _peer, goal, facing, braceArm) =>
        fittedStaffRetreatClear(contacts.world, crew, id, goal, facing, dt, undefined, braceArm),
    });
    const agents0 = buildAgents(contacts, crew, ctrl.snapshot());
    traffic.observe(0, agents0);
    traffic.plan(cookId, [w.cookPos.x, w.cookPos.y], w.cookGoal as FloorPoint, Math.PI / 2);
    traffic.plan(robotId, [rObj.pose.t[0], rObj.pose.t[1]], [6.2, 3.55]);
    traffic["setPlan"](traffic["tracks"].get(cookId)!, "hold", [[w.cookPos.x, w.cookPos.y]], robotId, "optimus-01 making way");
    traffic["setPlan"](traffic["tracks"].get(robotId)!, "make-way", [[6.2, 13.85]], cookId, "clear chef-line's way");
    const robotBlocked = new Map<string, TrafficBlocker>([
      [cookId, { fraction: 1, agents: [], away: {} }],
      [robotId, { fraction: 0, agents: [cookId], away: { [cookId]: [-cookAway[0], -cookAway[1]] } }],
    ]);
    for (let t = 0; t <= TRAFFIC_STALL_S + 0.3; t += 0.2) {
      traffic.observe(0.2, agents0, robotBlocked);
    }
    const retreat = traffic.current(cookId)!;
    expect(retreat).toMatchObject({ state: "make-way", waitFor: robotId, facing: w.cookPos.yaw });
    expect(traffic.current(robotId)).toMatchObject({ state: "hold", waitFor: cookId });
    expect(traffic.waitingForSeparation(robotId)).toBe(true);

    const target = retreat.route[0]!;
    crew.dispatch({
      staff_id: cookId, seq: 2, preset: "p95", activity: "walk",
      goal: { x: target[0], y: target[1], yaw: w.cookPos.yaw }, via: [], walk_facing_rad: w.cookPos.yaw,
    });
    const parked = ctrl.snapshot();
    const refit = { pose: (id: string, f: number) => crew.previewFraction(id, f), physical: () => [] };
    let remaining = Infinity, gap = g0.gap;
    for (let step = 0; step < 3 * hz && remaining > 0.06; step++) {
      const prop = crew.propose(dt).map(s => retreat.braceArm ? crew.steadyFreeArm(s.staff_id, retreat.braceArm) : s);
      const acc = contacts.resolve(cad, parked, parked, prop, pkt => sync(pkt), [], new Map(), dt, [], undefined, refit);
      expect(acc.get(cookId)).toBe(1);
      crew.commitFraction(cookId, 1);
      const cf = crew.frames()[0]!.root;
      gap = solidGap(
        robSolid,
        contacts.world.committedPose(robotId)!.links[w.robotLink]!,
        cookSolid,
        contacts.world.committedPose(cookId)!.links[w.cookLink]!,
      ).gap;
      expect(gap).toBeGreaterThan(g0.gap);
      remaining = Math.hypot(cf.x - target[0], cf.y - target[1]);
    }
    expect(remaining).toBeLessThanOrEqual(0.06);
    expect(gap).toBeGreaterThan(0.15);
  }
}, 90000);

test.each([30, 32] as const)("P95 chef-line separates from archived idle Optimus thumb/thigh contact in full MealWorkcell without teleporting, walks to the board, and completes measured knife cuts at %i Hz (uq8xi)", async (hz) => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  const dt = 1 / hz;
  const kitchen = (await loader.parseAsync(await readKitchen("assets/commissary_catering_3200.glb").arrayBuffer(), "")).scene;
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", base).href);
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", base).href);
  installEquipmentContacts(kitchen, manifest, (await loader.parseAsync(await readKitchen("fixtures/equipment_contacts.glb").arrayBuffer(), "")).scene);
  const scene = new Scene();
  scene.add(kitchen);
  const movers = createKitchenMovers(kitchen, manifest);
  scene.add(movers.rack);
  const room = manifest.room_shell;
  const equipment = addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m);
  const contacts = new ServiceContacts(kitchen, movers, equipment, manifest.fixtures);
  const cadFleet = new KitchenCadFleet();
  scene.add(cadFleet.group);
  const controller = new CommissaryFleetController(site, "service");
  thermal.initSync({ module: await readKitchen("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const twin = await import(new URL("twin/frob_kitchen_twin.js", base).href);
  twin.initSync({ module: await readKitchen("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  const cold = await import(new URL("twin/frob_kitchen_cold.js", base).href);
  cold.initSync({ module: await readKitchen("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold);
  const stations = mealStations(manifest.fixtures);
  const props = await MealProps.load(stations, async id =>
    (await loader.parseAsync(await readKitchen("meal/" + id + ".glb").arrayBuffer(), "")).scene);
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, rigs, lab, props);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  // Raw-storage state as washed produce reaches the board while P50 chef-prep covers soup-water,
  // so P95 chef-line organically receives the knife assignment from KitchenMealService.
  for (const done of ["board-setup", "produce", "base", "water", "dry", "wash", "board", "beans"] as const) {
    batch.completed.add(done);
  }
  Object.assign(batch.lots.produce, { at: "board", kg: 0.8646604553125, holder: null });
  Object.assign(batch.lots.beans, { at: "soup", kg: 0.97097116703125, holder: null });
  Object.assign(batch.lots["dry-pasta"], { at: "pasta", kg: 0.708738078125, holder: null });
  Object.assign(batch.lots.base, { at: "soup", kg: 3.1636470745, holder: null });
  cell.start("hybrid", "minestrone", batch);

  const w = recorded.thumbThigh;
  const grip = recorded.tick10320.robot.startGrip;
  const rObj = controller.robots.find(r => r.id === robotId)!;
  rObj.pose = { t: [w.robotInit.x, w.robotInit.y, 0], q: [0, 0, Math.sin(w.robotInit.yaw / 2), Math.cos(w.robotInit.yaw / 2)] };
  rObj.yaw_rad = w.robotInit.yaw;
  rObj.linear_vel_mps = [0, 0, 0];
  rObj.angular_vel_rps = [0, 0, 0];

  const internal = cell as unknown as {
    crew: KitchenStaffCrew;
    people: ReturnType<KitchenStaffCrew["frames"]>;
    commandSeq: number;
  };
  internal.crew.release("chef-prep");
  internal.crew.dispatch({ staff_id: "chef-prep", seq: 10, preset: "p50", at: { x: 13.8, y: 8.2, yaw: 0 }, goal: { x: 13.8, y: 8.2, yaw: 0 }, activity: "walk" });
  internal.crew.release(cookId);
  internal.crew.dispatch({ staff_id: cookId, seq: 11, preset: "p95", at: w.cookPos, goal: w.cookPos, activity: "walk" });
  internal.people = internal.crew.frames();
  internal.commandSeq = 20;

  const sync = (p: FleetPacket) => {
    cadFleet.sync(p.robots, robotId, null, false);
    cadFleet.restoreWorkGrip(robotId, { ...cadFleet.saveWorkGrip(robotId)!, ...grip });
  };
  contacts.resolve(cadFleet, controller.snapshot(), controller.snapshot(), internal.crew.propose(dt), sync, [], new Map(), dt, []);
  const robSolid = contacts.world.agentSolids(robotId).find(s => s.link === w.robotLink && s.shape === w.robotShape)!.solid;
  const cookSolid = contacts.world.agentSolids(cookId).find(s => s.link === w.cookLink && s.shape === w.cookShape)!.solid;
  const cookPose = contacts.world.committedPose(cookId)!.links[w.cookLink]!;
  for (let it = 0; it < 12; it++) {
    const lp = contacts.world.committedPose(robotId)!.links[w.robotLink]!;
    const g = solidGap(robSolid, lp, cookSolid, cookPose);
    const n2 = Math.hypot(g.n[0], g.n[1]);
    if (n2 < 1e-6) break;
    const shift = (w.archivedGapM - g.gap) / (n2 * n2);
    rObj.pose.t[0] += g.n[0] * shift;
    rObj.pose.t[1] += g.n[1] * shift;
    contacts.resolve(cadFleet, controller.snapshot(), controller.snapshot(), internal.crew.propose(dt), sync, [], new Map(), dt, []);
  }
  const g0 = solidGap(robSolid, contacts.world.committedPose(robotId)!.links[w.robotLink]!, cookSolid, cookPose);
  expect(g0.gap).toBeGreaterThan(0);
  expect(g0.gap).toBeLessThan(1e-7);
  expect(g0.n[0] * w.archivedNormal[0] + g0.n[1] * w.archivedNormal[1] + g0.n[2] * w.archivedNormal[2]).toBeGreaterThan(0.99);
  const startPeerGaps = contacts.world.gapsBetween({ agent: robotId }, { agent: cookId }, 0.05);
  expect(startPeerGaps.length).toBeGreaterThan(0);
  expect(Math.min(...startPeerGaps.map(x => x.gap_m))).toBeGreaterThan(0);

  let packet = controller.snapshot();
  sync(packet);
  const optStart: FloorPoint = [rObj.pose.t[0], rObj.pose.t[1]];
  let sawKnifeAssignedToP95 = false, sawThumbThighBlock = false, maxPeerGap = g0.gap, maxOptDrive = 0, rigidOverlaps = 0;

  for (let step = 0; step < Math.ceil(300 / dt); step++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleInput);
    cell.afterStep(packet);
    if (batch.assignments.get(cookId)?.id === "knife") sawKnifeAssignedToP95 = true;
    const cp = contacts.last?.agents.get(cookId);
    if (cp && cp.fraction === 0 && cp.contacts.some(c =>
      (c.a.agent === robotId && c.b.agent === cookId) || (c.a.agent === cookId && c.b.agent === robotId))) {
      sawThumbThighBlock = true;
    }
    for (const c of contacts.last?.contacts ?? []) {
      if (!c.compliant && c.gap_m < -1e-6 &&
          (c.a.agent === cookId || c.b.agent === cookId || c.a.agent === robotId || c.b.agent === robotId)) {
        rigidOverlaps++;
      }
    }
    const rPose = contacts.world.committedPose(robotId)?.links[w.robotLink];
    const cPose = contacts.world.committedPose(cookId)?.links[w.cookLink];
    if (rPose && cPose) maxPeerGap = Math.max(maxPeerGap, solidGap(robSolid, rPose, cookSolid, cPose).gap);
    maxOptDrive = Math.max(maxOptDrive, Math.hypot(rObj.pose.t[0] - optStart[0], rObj.pose.t[1] - optStart[1]));
    if (batch.completed.has("knife")) break;
  }

  expect(sawKnifeAssignedToP95).toBe(true);
  expect(sawThumbThighBlock).toBe(true);
  expect(maxOptDrive).toBeGreaterThan(0.25);
  expect(maxPeerGap).toBeGreaterThan(0.5);
  expect(rigidOverlaps).toBe(0);
  expect(batch.completed.has("knife")).toBe(true);
  expect(batch.history.find(h => h.id === "knife")?.worker).toBe(cookId);
  const cuts = batch.cutting.snapshot();
  expect(cuts.strokes).toBeGreaterThanOrEqual(480);
  expect(cuts.fractureWorkJ).toBeGreaterThan(200);
  expect(cuts.last?.receipt?.length ?? 0).toBeGreaterThan(0);
  expect(Math.abs(cuts.last?.energyResidualJ ?? 1)).toBeLessThan(1e-9);
  cell.dispose();
}, 180_000);
