import {beforeAll, expect, test} from "bun:test";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {ARCHETYPE_CATALOG} from "./kitchen/frankensim_physics";
import {CommissaryFleetController, manifestFromKitchenFiles, quatFromRpy} from "./kitchen/lie_fleet";
import {KitchenWalkMap} from "./kitchen/meal_navigation";
import type {FloorPoint} from "./kitchen/meal_service";
import {convexHull, MealTraffic, SEPARATION_DOCK_M, TRAFFIC_STALL_S, trafficDispatch, type TrafficAgent} from "./kitchen/meal_traffic";

const pickup = "optimus-01", parked = "quad-arm-01";
// Cold service after draining the hotel, 30 Hz. Both floor motors reported zero effort.
const recorded: Record<string, [number, number, number]> = {
  [pickup]: [7.367274668144914, 2.222215172186652, -1.3219077943714534],
  [parked]: [7.162145253850314, 1.5100144177894994, 3.105493839179476],
  "g1-01": [12.005719931728244, 6.699168620329505, -1.5288213568231637],
};
const route: FloorPoint[] = [[7.5,1.7], [9.5,1.7], [9.5,3.7], [13.3,7.1],
  [13.2355394430,8.6330000002], [13.8855394430,8.6330000001]];
const neutral = {source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0};
let room: ReturnType<typeof manifestFromKitchenFiles>;
beforeAll(async () => {
  const read = (kind:string) => Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200." + kind, import.meta.url)).json();
  room = manifestFromKitchenFiles(await read("site_metadata.json"), await read("scene3d.v1.json"));
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});

function approach() {
  const fleet = new CommissaryFleetController(room,"service");
  fleet.startServiceShift("hybrid");
  for (const robot of fleet.robots) {
    const [x,y,yaw] = recorded[robot.id]!;
    robot.pose = {t:[x,y,0], q:quatFromRpy(0,0,yaw)};
    robot.yaw_rad = yaw;
    fleet.setTaskPath(robot.id, [robot.id === parked ? [6.95,1.55,0] : [x,y,0]], "Stand by");
  }
  const sendToStove = () => fleet.setTaskPath(pickup, route.map(([x,y]) => [x,y,0]), "Collect drained pasta",
    {yaw:0,toleranceM:.008,faceDockOnApproach:"at-apron"});
  sendToStove();
  const packet = () => fleet.step(1/30,neutral);
  return {fleet,packet,sendToStove};
}

function observed(fleet: CommissaryFleetController, workingDog = false): TrafficAgent[] {
  return fleet.robots.map(robot => {
    const [x, y] = robot.pose.t, yaw = robot.yaw_rad, body = ARCHETYPE_CATALOG[robot.archetype_id]!;
    const c = Math.cos(yaw), s = Math.sin(yaw), corners: FloorPoint[] = [];
    for (const forward of [-body.hull_half_len_m, body.hull_half_len_m]) {
      for (const left of [-body.hull_half_wid_m, body.hull_half_wid_m]) {
        corners.push([x + forward*c - left*s, y + forward*s + left*c]);
      }
    }
    return {
      id: robot.id, kind: "robot", position: [x, y], yaw, footprint: convexHull(corners),
      activity: robot.id === pickup ? "crossing" : robot.id === parked && workingDog ? "working" : "idle",
      shieldPeer: robot.wm_fusion.shield_peer,
    };
  });
}

test("the wide stove approach makes progress past a parked G1, but pacing on it still stalls", () => {
  const {fleet,packet} = approach();
  const opt = fleet.robots.find(r => r.id === pickup)!;
  const start: FloorPoint = [9.5,3.7], goal = route.at(-1)!;
  opt.yaw_rad = .73;
  opt.pose = {t:[...start,0], q:quatFromRpy(0,0,opt.yaw_rad)};
  // MealWorkcell routes the chassis east of the traffic map's first corner.
  const aisle: FloorPoint[] = [[13.5,5.3], [13.6,7.1], ...route.slice(-2)];
  fleet.setTaskPath(pickup, aisle.map(([x,y]) => [x,y,0]), "Collect drained pasta",
    {yaw:0,toleranceM:.008,faceDockOnApproach:"at-apron"});
  const floor = new KitchenWalkMap(fleet.map.room_width_m,fleet.map.room_depth_m,fleet.map.static_aabbs,.30,1.85);
  const traffic = new MealTraffic(floor,fleet.map.room_width_m,fleet.map.room_depth_m);
  const seen = observed(fleet);
  traffic.observe(0,seen);
  for (const a of seen) traffic.plan(a.id,a.position,a.id === pickup ? goal : a.position);
  const first = traffic.current(pickup)!;
  expect(first.state).toBe("go");
  expect(first.route[0]![0]).toBeLessThan(aisle[0]![0]);
  const samples: TrafficAgent[][] = [];
  for (let tick=1;tick<=180;tick++) {
    packet();
    if (tick%5 === 0) {
      const frame = observed(fleet);
      traffic.observe(1/6,frame);
      samples.push(frame);
    }
  }
  expect(opt.pose.t[1]).toBeGreaterThan(6);
  expect(traffic.revision(pickup)).toBe(first.revision);
  // Repeatedly covering the same ground must not buy another stall interval.
  for (let i=0;i<12*TRAFFIC_STALL_S;i++) traffic.observe(1/6,samples.at(i%2 ? -1 : -3)!);
  expect(traffic.current(pickup)!.reason).toBe("stalled");
  expect(traffic.current(pickup)!.goal).toEqual(goal);
});

test.each(["idle","working","leaving","pinned"] as const)("an empty kitchen robot respects the %s quadruped at the south stove approach", activity => {
  const {fleet,packet,sendToStove} = approach();
  const opt = fleet.robots.find(r => r.id === pickup)!, dog = fleet.robots.find(r => r.id === parked)!;
  const floor = new KitchenWalkMap(fleet.map.room_width_m,fleet.map.room_depth_m,fleet.map.static_aabbs,.30,1.85);
  const traffic = new MealTraffic(floor,fleet.map.room_width_m,fleet.map.room_depth_m);
  const travel = (id:string) => {
    const r = fleet.robots.find(r => r.id === id)!, [x,y] = recorded[id]!;
    return Math.hypot(r.pose.t[0]-x,r.pose.t[1]-y);
  };
  for (let i=0;i<150;i++) packet();
  expect(travel(pickup)).toBeLessThan(1e-7);
  expect(opt.mechanics.contact.bumper_force_n).toBe(0);
  expect(opt.wm_fusion.min_clearance_m).toBeCloseTo(.1085964937,7);
  const seen = observed(fleet,activity === "working");
  traffic.observe(0,seen);
  for (const a of seen) {
    const goal:FloorPoint = a.id===pickup?route.at(-1)!:a.id===parked?[activity==="leaving"?5.8:6.95,1.55]:a.position;
    traffic.plan(a.id,a.position,goal);
  }
  for (let t=0;t<2*TRAFFIC_STALL_S;t+=.2) traffic.observe(.2,seen);
  const yielding = traffic.current(parked)!;
  if (activity === "pinned") {
    // Keep reporting the original measured feet as a physically denied sidestep would.
    // The traffic controller must give up on a peer that cannot get clear for now.
    for (let i = 0; i < 150 && traffic.current(parked)?.reason !== "cannot get clear"; i++) traffic.observe(.2, seen);
    expect(traffic.current(parked)?.reason).toBe("cannot get clear");
    const heldFrom = traffic.now;
    for (let t = 0; t < 3*TRAFFIC_STALL_S; t += .2) traffic.observe(.2, seen);
    expect(traffic.events.some(e => e.t > heldFrom && e.id === parked && e.reason === "separate from " + pickup)).toBe(false);
    return;
  }
  if (activity !== "idle") {
    expect(traffic.events.some(e => e.id === parked && e.reason === "separate from " + pickup)).toBe(false);
    if (activity === "leaving") {
      expect(yielding.goal).toEqual([5.8,1.55]);
      return;
    }
    expect(yielding.state).toBe("go");
    for (let i=0;i<150;i++) packet();
    expect(travel(pickup)).toBeLessThan(1e-7);
    expect(travel(parked)).toBeLessThan(1e-7);
    return;
  }
  expect(traffic.current(pickup)).toMatchObject({state:"hold",waitFor:parked});
  expect(opt.wm_fusion.shield_peer).toBe(parked);
  expect(yielding).toMatchObject({state:"make-way",waitFor:pickup,facing:dog.yaw_rad});
  const start:FloorPoint = [dog.pose.t[0],dog.pose.t[1]], move = trafficDispatch(yielding,start);
  expect(floor.clear(start,move.stand)).toBe(true);
  fleet.setTaskPath(pickup,[[...traffic.current(pickup)!.route[0]!,0]],"Hold for the quadruped",{yaw:opt.yaw_rad,toleranceM:SEPARATION_DOCK_M});
  fleet.setTaskPath(parked,[...move.via,move.stand].map(([x,y]) => [x,y,0]),"Clear the stove approach",
    {yaw:move.facing,toleranceM:SEPARATION_DOCK_M,faceDockOnApproach:true});
  for (let i=0;i<360&&!fleet.isTaskDocked(parked);i++) packet();
  expect(fleet.isTaskDocked(parked)).toBe(true);
  expect(travel(parked)).toBeGreaterThan(.4);
  expect(travel(pickup)).toBeLessThan(.01);
  sendToStove();
  for (let i=0;i<240&&opt.active_path_idx<1;i++) packet();
  expect(opt.active_path_idx).toBeGreaterThanOrEqual(1);
  expect(travel(pickup)).toBeGreaterThan(.30);
});

test("a nearby parked quadruped leaves an outward motor command clear", () => {
  const {fleet, packet} = approach();
  const robot = fleet.robots.find(r => r.id === pickup)!;
  for (let i = 0; i < 150; i++) packet();
  expect(robot.wm_fusion.shield_peer).toBe(parked);
  // At the same feet, the northern traffic waypoint takes the chassis away from the quadruped.
  fleet.setTaskPath(pickup, [[7.75, 5.95, 0]], "Leave the south aisle");
  packet();
  expect(robot.wm_fusion.min_clearance_m).toBeCloseTo(.1085964937, 7);
  expect(robot.wm_fusion.shield_peer).toBeUndefined();
});
