import {beforeAll, expect, spyOn, test} from "bun:test";
import {Scene} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import metadata from "../static/kitchen/assets/commissary_catering_3200.site_metadata.json";
import scene from "../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {ARCHETYPE_CATALOG} from "./kitchen/frankensim_physics";
import {CommissaryFleetController, manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {ServiceContacts} from "./kitchen/meal_contacts";
import {floorRectGap} from "./kitchen/patrol_footprint";
import {patrolWorld} from "./kitchen/patrol_world_family";
import {PatrolTraffic, type PatrolMover} from "./kitchen/patrol_traffic";
import {cameraCommand} from "./kitchen/weighted_camera";

const map = manifestFromKitchenFiles(metadata, scene);

beforeAll(async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});

/** Drive the page's own patrol and note how far each robot gets, its longest stand and the closest two chassis come. */
function drive(fleet: CommissaryFleetController, seconds: number) {
  const robots = new Map<string, {x: number; y: number; metres: number; legs: number; goal: string; still: number; longest: number}>();
  let closest = Infinity;
  for (let i = 0; i < seconds * 30; i++) {
    const state = fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
    const bodies = state.robots.map(r => {
      const spec = ARCHETYPE_CATALOG[r.archetype_id]!, {x, y, yaw} = r.pose_blender_m;
      return {x, y, c: Math.cos(yaw), s: Math.sin(yaw), length: spec.chassisHull?.halfLen ?? spec.hull_half_len_m,
        width: spec.chassisHull?.halfWid ?? spec.hull_half_wid_m};
    });
    bodies.forEach((a, n) => bodies.slice(0, n).forEach(b => { closest = Math.min(closest, floorRectGap(a, b).gap); }));
    for (const r of state.robots) {
      const {x, y} = r.pose_blender_m;
      const row = robots.get(r.id) ?? {x, y, metres: 0, legs: 0, goal: r.goal_waypoint, still: 0, longest: 0};
      const moved = Math.hypot(x - row.x, y - row.y);
      row.metres += moved;
      row.still = moved * 30 < 0.03 ? row.still + 1 / 30 : 0;
      row.longest = Math.max(row.longest, row.still);
      if (r.goal_waypoint !== row.goal) { row.legs++; row.goal = r.goal_waypoint; }
      row.x = x; row.y = y;
      robots.set(r.id, row);
    }
  }
  return {robots: [...robots].map(([id, r]) => ({id, ...r})), closest};
}

test("every patrol robot keeps getting to its stops, and none runs into another", () => {
  for (const native of [true, false]) {
    const fleet = new CommissaryFleetController(map, "patrol", undefined, native);
    fleet.routePatrolTraffic();
    const {robots, closest} = drive(fleet, 90);
    expect(robots).toHaveLength(4);
    for (const r of robots) {
      expect(r.legs, `${r.id} ${JSON.stringify(r)}`).toBeGreaterThanOrEqual(3);
      expect(r.longest, `${r.id} ${JSON.stringify(r)}`).toBeLessThan(20);
    }
    expect(closest).toBeGreaterThan(0);
  }
}, 120_000);

test("the patrol keeps moving when the scene's exact contacts have the last word", async () => {
  const at = (path: string) => new URL(`../static/kitchen/${path}`, import.meta.url), loader = new GLTFLoader();
  const glb = async (path: string) => (await loader.parseAsync(await Bun.file(at(path)).arrayBuffer(), "")).scene;
  const room = structuredClone(scene), model = await glb("assets/commissary_catering_3200.glb");
  const {installEquipmentContacts} = await import(at("equipment.mjs").href);
  installEquipmentContacts(model, room, await glb("fixtures/equipment_contacts.glb"));
  const {createKitchenMovers, addRichKitchenProps} = await import(at("kitchen_scene.mjs").href);
  const {width_m, depth_m, ceiling_height_m} = room.room_shell;
  const contacts = new ServiceContacts(model, createKitchenMovers(model, room),
    addRichKitchenProps(new Scene(), width_m, depth_m, ceiling_height_m), room.fixtures);
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(metadata, room), "patrol"), cad = new KitchenCadFleet();
  fleet.routePatrolTraffic();
  fleet.setMotionAcceptance((a, b) => contacts.patrol(cad, a, b), {coldRoomDoors: false, articulatedRobots: true, movingFixtures: true});
  // The tug's steering linkage used to catch on its own kingpin and hold it for good within ten seconds.
  for (const r of drive(fleet, 40).robots) {
    expect(r.legs, `${r.id} ${JSON.stringify(r)}`).toBeGreaterThanOrEqual(1);
    expect(r.longest, `${r.id} ${JSON.stringify(r)}`).toBeLessThan(20);
  }
}, 300_000);

test("routes are planned for the whole robot, arm included, when the scene checks its links one by one", () => {
  // Planned as a bare base, the arm robot turned round between two prep tables and its gripper held it there for 36 s.
  const plan = spyOn(PatrolTraffic.prototype, "update");
  try {
    const fleet = new CommissaryFleetController(map, "patrol"), whole = ARCHETYPE_CATALOG["mobile-manipulator"]!;
    fleet.routePatrolTraffic();
    fleet.setMotionAcceptance(() => ({robots: new Map(), staff: new Map()}) as never, {coldRoomDoors: false, articulatedRobots: true, movingFixtures: true});
    try { fleet.step(1 / 30, cameraCommand(null, 0)); } catch { /* Only the plan made before the contact check matters here. */ }
    const arm = plan.mock.calls.at(-1)![2].find(m => m.id === "mobile-manip-01")!;
    expect(arm.length).toBeGreaterThanOrEqual(whole.hull_half_len_m);
    expect(arm.width).toBeGreaterThanOrEqual(whole.hull_half_wid_m);
    expect(arm.height).toBeGreaterThanOrEqual(whole.height_m);
    expect(whole.chassisHull!.halfLen).toBeLessThan(0.5 * whole.hull_half_len_m);
  } finally {
    plan.mockRestore();
  }
});

test("without timed routes the tug and the courier stop nose to nose for good", () => {
  const {robots} = drive(new CommissaryFleetController(map, "patrol", undefined, false), 60);
  for (const id of ["ackermann-tug-01", "omni-courier-01"]) {
    const r = robots.find(r => r.id === id)!;
    expect(r.legs).toBe(0);
    expect(r.longest).toBeGreaterThan(30);
  }
}, 60_000);

test("service shifts and seeded worlds keep their own routes", () => {
  const run = (make: () => CommissaryFleetController, route: boolean) => {
    const fleet = make();
    if (route) fleet.routePatrolTraffic();
    for (let i = 0; i < 90; i++) fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
    return fleet.snapshot().robots.map(r => [r.id, r.pose_blender_m, r.planned_path_m]);
  };
  for (const make of [() => new CommissaryFleetController(map, "service", undefined, false),
    () => new CommissaryFleetController(map, "patrol", undefined, false, "fixed-map", patrolWorld(3))]) {
    expect(run(make, true)).toEqual(run(make, false));
  }
});

/** A corridor 1.5 m wide between two walls, opening into a hall at each end. */
const corridor = {width: 6, depth: 14, key: "corridor", boxes: [
  {min_m: [0, 4, 0], max_m: [2.25, 10, 2]}, {min_m: [3.75, 4, 0], max_m: [6, 10, 2]}]};
const mover = (id: string, motion: PatrolMover["motion"], y: number, goalY: number, extra: Partial<PatrolMover> = {}): PatrolMover =>
  ({id, motion, x: 3, y, yaw: goalY > y ? Math.PI / 2 : -Math.PI / 2, length: 0.45, width: 0.29, height: 0.5, speed: 1, goal: [3, goalY], ...extra});

/** Follow the routes exactly, as a robot with perfect control would. */
function follow(movers: PatrolMover[], seconds: number, check: (now: number) => void = () => {}) {
  const traffic = new PatrolTraffic();
  const reached = new Map<string, number>();
  for (let i = 0; i < seconds * 30; i++) {
    const now = i / 30;
    traffic.update(now, corridor, movers);
    for (const m of movers) {
      const to = traffic.steer(m, now);
      if (!to) continue;
      const dx = to.x - m.x, dy = to.y - m.y, d = Math.hypot(dx, dy);
      const pace = (to.back ? 0.22 : 0.9 * m.speed) / 30;
      if (to.wait || d < 0.01) continue;
      const want = Math.atan2(dy, dx) + (to.back ? Math.PI : 0), bend = Math.atan2(Math.sin(want - m.yaw), Math.cos(want - m.yaw));
      m.yaw += Math.max(-1.9 / 30, Math.min(1.9 / 30, bend));
      const along = Math.min(1, pace / d) * Math.max(0, Math.cos(bend));
      m.x += dx * along; m.y += dy * along;
      if (!reached.has(m.id) && Math.hypot(m.goal[0] - m.x, m.goal[1] - m.y) < 0.48) reached.set(m.id, now);
    }
    check(now);
  }
  return reached;
}

test("two robots nose to nose in a corridor too narrow to pass both get through", () => {
  // The second one is caught inside and has to back out: there is no room to turn round.
  const movers = [mover("a-cart", "tracked", 6, 12.5), mover("b-dog", "legged", 8, 1.5, {length: 0.8})];
  let closest = Infinity;
  const reached = follow(movers, 60, () => {
    const [a, b] = movers.map(m => ({x: m.x, y: m.y, c: Math.cos(m.yaw), s: Math.sin(m.yaw), length: m.length, width: m.width}));
    closest = Math.min(closest, floorRectGap(a!, b!).gap);
  });
  expect([...reached.keys()].sort()).toEqual(["a-cart", "b-dog"]);
  expect(closest).toBeGreaterThan(0);
});

test("a long robot wedged across a narrow aisle straightens up and backs out instead of swinging round", () => {
  // 1.8 m from tail to gripper in a corridor 1.5 m wide.
  const arm = mover("arm", "diff", 7, 1.5, {yaw: 130 * Math.PI / 180, length: 0.9, width: 0.44});
  const traffic = new PatrolTraffic();
  traffic.update(0, corridor, [arm]);
  const inside = traffic.timed("arm").slice(1).filter(p => p.y > 4.5 && p.y < 9.5);
  expect(inside.length).toBeGreaterThan(10);
  expect(inside.at(-1)!.y).toBeLessThan(5);
  for (const p of inside) expect(Math.sin(p.yaw)).toBeGreaterThan(0.99);
});

test("no route turns a robot where its body does not fit", () => {
  // On 2026-12-27 the arm robot was sent into a half turn between two prep tables and stood there with its gripper on one.
  const walls = corridor.boxes.map(({min_m: a, max_m: b}) =>
    ({x: (a[0]! + b[0]!) / 2, y: (a[1]! + b[1]!) / 2, c: 1, s: 0, length: (b[0]! - a[0]!) / 2, width: (b[1]! - a[1]!) / 2}));
  const eighth = Math.PI / 4, bodies = {diff: {length: 0.9, width: 0.44}, legged: {length: 0.53, width: 0.25}};
  let turns = 0;
  for (const motion of ["diff", "legged"] as const) for (const goalY of [1.5, 12.5]) for (const x of [2.6, 3, 3.4]) {
    for (let y = 2.5; y < 12; y += 0.5) for (let dir = 0; dir < 8; dir++) {
      const robot = mover("robot", motion, y, goalY, {x, yaw: dir * eighth, ...bodies[motion]});
      const gap = (at: {x: number; y: number}, yaw: number) => Math.min(...walls.map(w =>
        floorRectGap({x: at.x, y: at.y, c: Math.cos(yaw), s: Math.sin(yaw), length: robot.length, width: robot.width}, w).gap));
      // The planner works on the middle of a quarter-metre cell, so judge the start there too.
      const cell = {x: (Math.floor(x / 0.25) + 0.5) * 0.25, y: (Math.floor(y / 0.25) + 0.5) * 0.25};
      if (gap(cell, robot.yaw) < 0.06) continue;
      const traffic = new PatrolTraffic();
      traffic.update(0, corridor, [robot]);
      const route = traffic.timed("robot").map((p, i) => i ? p : {...p, ...cell});
      for (let i = 1; i < route.length; i++) {
        const a = Math.round(route[i - 1]!.yaw / eighth), bend = ((Math.round(route[i]!.yaw / eighth) - a + 12) % 8 + 8) % 8 - 4;
        if (!bend) continue;
        turns++;
        const swing = (side: number) => Math.min(...Array.from({length: Math.abs(bend)}, (_, q) => gap(route[i - 1]!, (a + side * (q + 1)) * eighth)));
        // Half a turn may go either way round.
        const free = Math.abs(bend) === 4 ? Math.max(swing(1), swing(-1)) : swing(Math.sign(bend));
        expect(free, `${motion} from (${x}, ${y}) facing ${dir * 45} to ${goalY}, step ${i}`).toBeGreaterThan(0.059);
      }
    }
  }
  expect(turns).toBeGreaterThan(200);
});

test("two robots that stand close together can always wait or drive apart", () => {
  // Moved to the middle of their cells, these two would touch. The planner then allowed them nothing at all, for good.
  const hall = {width: 12, depth: 12, key: "hall", boxes: []};
  let close = 0;
  for (let i = 0; i < 6; i++) for (let j = 0; j < 6; j++) for (const [left, right] of [[101, -31], [80, 200], [15, -70], [135, 45]] as const) {
    const tug = mover("tug", "ackermann", 5 + i * 0.045, 1.5, {x: 5 + j * 0.045, yaw: left * Math.PI / 180});
    const dog = mover("dog", "legged", tug.y + 0.83, 10.5, {x: tug.x + 0.39, yaw: right * Math.PI / 180, length: 0.53, width: 0.25});
    const [a, b] = [tug, dog].map(m => ({x: m.x, y: m.y, c: Math.cos(m.yaw), s: Math.sin(m.yaw), length: m.length, width: m.width}));
    const gap = floorRectGap(a!, b!).gap;
    if (gap < 0.01 || gap > 0.3) continue;
    close++;
    const traffic = new PatrolTraffic();
    traffic.update(0, hall, [tug, dog]);
    traffic.update(0.03, hall, [tug, dog]);
    for (const m of [tug, dog]) {
      const route = traffic.timed(m.id), end = route.at(-1)!;
      expect(route.length, `${m.id} at ${m.x.toFixed(2)}, ${m.y.toFixed(2)}, ${left}/${right}, gap ${gap.toFixed(2)}`).toBeGreaterThan(5);
      expect(Math.hypot(end.x - m.x, end.y - m.y), `${m.id} at ${m.x.toFixed(2)}, ${m.y.toFixed(2)}, ${left}/${right}`).toBeGreaterThan(1);
    }
  }
  expect(close).toBeGreaterThan(30);
});

test("a robot backs along its route past something close by instead of stopping where the shield's push holds it", () => {
  const fleet = new CommissaryFleetController(map, "patrol") as any;
  fleet.routePatrolTraffic();
  const [tug, courier] = ["ackermann-tug-01", "omni-courier-01"].map(id => fleet.robots.find((r: any) => r.id === id));
  const half = (r: any) => { const spec = ARCHETYPE_CATALOG[r.archetype_id]!; return spec.chassisHull?.halfLen ?? spec.hull_half_len_m; };
  const put = (r: any, x: number) => { r.pose = {q: [0, 0, 0, 1], t: [x, 13.4, 0]}; r.yaw_rad = 0; };
  // The courier stands 30 cm behind the tug, whose route goes 15 cm back and rests there.
  put(tug, 11);
  put(courier, 11 - half(tug) - half(courier) - 0.3);
  for (const r of fleet.robots) r.patrolStartDelayS = 0;
  fleet.traffic.steer = (m: any) => m.id === tug.id ? {x: 10.85, y: 13.4, wait: m.x < 10.86, back: true} : {x: m.x, y: m.y, wait: true, back: false};
  let back = 0, closest = Infinity;
  for (let i = 0; i < 6 * 30; i++) {
    const state = fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
    const x = (id: string) => state.robots.find((r: any) => r.id === id).pose_blender_m.x;
    back = 11 - x(tug.id);
    closest = Math.min(closest, x(tug.id) - x(courier.id) - half(tug) - half(courier));
  }
  expect(back).toBeGreaterThan(0.13);
  expect(closest).toBeGreaterThan(0.12);
});

test("a car-like robot that has to go back the way it came drives a turn instead of spinning", () => {
  const tug = mover("tug", "ackermann", 11.8, 1.5, {yaw: Math.PI / 2});
  const traffic = new PatrolTraffic();
  traffic.update(0, corridor, [tug]);
  const route = traffic.timed("tug");
  expect(route.length).toBeGreaterThan(20);
  for (let i = 1; i < route.length; i++) {
    const a = route[i - 1]!, b = route[i]!, turn = Math.abs(Math.atan2(Math.sin(b.yaw - a.yaw), Math.cos(b.yaw - a.yaw)));
    // A 0.9 m turning radius: no more than about 1.1 rad for each metre driven.
    expect(turn).toBeLessThanOrEqual(1.35 * Math.hypot(b.x - a.x, b.y - a.y) + 0.02);
  }
  expect(route.at(-1)!.y).toBeLessThan(2.2);
});

test("PatrolTraffic.search returns the full-horizon escape rather than an earlier dead-end closer to the goal", () => {
  // Single-lane hallway 1.2 m wide so A* reaches k >= HORIZON - 4 inside the search budget while backing away from the goal.
  const lane = {
    width: 6,
    depth: 14,
    key: "single-lane",
    boxes: [
      {min_m: [0, 0, 0], max_m: [2.4, 14, 2]},
      {min_m: [3.6, 0, 0], max_m: [6, 14, 2]},
    ],
  };
  const traffic = new PatrolTraffic();
  const slowA = mover("a-cart", "tracked", 7.5, 1.0, {speed: 0.25});
  const yieldB = mover("b-dog", "legged", 5.0, 12.5, {length: 0.53, width: 0.25, speed: 1.0});
  traffic.update(0, lane, [slowA, yieldB]);
  traffic.update(0.03, lane, [slowA, yieldB]);
  const routeB = traffic.timed("b-dog");
  // Positive observable: yieldB gets the full-horizon escape backing south out of slowA's way instead of a short dead-end north into slowA.
  expect(routeB.length).toBeGreaterThanOrEqual(130);
  expect(routeB.at(-1)!.y).toBeLessThan(3.0);
  expect(Math.max(...routeB.map(p => p.y))).toBeLessThanOrEqual(5.2);
  // Planted negative: without slowA blocking the hallway, yieldB drives north to its goal directly.
  const free = new PatrolTraffic();
  free.update(0, lane, [yieldB]);
  expect(free.timed("b-dog").at(-1)!.y).toBeGreaterThan(12.0);
});

test("wet_skid restart, archetype swap, and robot removal invalidate stale PatrolTraffic plans and promotions", () => {
  const fleet = new CommissaryFleetController(map, "patrol", undefined, false);
  fleet.routePatrolTraffic();
  fleet.setScenario("wet_skid");
  for (let i = 0; i < 60; i++) fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
  const tugBefore = fleet.snapshot().robots.find(r => r.id === "ackermann-tug-01")!;
  expect(tugBefore.pose_blender_m.y).toBeGreaterThan(7.0);
  const traffic = (fleet as unknown as { traffic: PatrolTraffic }).traffic;
  // Restart wet_skid: robots teleport back to lane starts with identical goals; stale plans must clear immediately.
  fleet.setScenario("wet_skid");
  expect(traffic.timed("ackermann-tug-01")).toHaveLength(0);
  fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
  expect(traffic.timed("ackermann-tug-01")[0]!.y).toBeLessThan(6.5);
  // Swapping an archetype drops its prior plan immediately.
  for (let i = 0; i < 6; i++) fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
  expect(traffic.timed("omni-courier-01").length).toBeGreaterThan(0);
  fleet.setRobotArchetype("omni-courier-01", "ackermann");
  expect(traffic.timed("omni-courier-01")).toHaveLength(0);
  // Removing a robot drops its cached plan, progress, and promotion entries.
  const promoted = (traffic as unknown as { promoted: Map<string, number>; progress: Map<string, unknown> });
  promoted.promoted.set("omni-courier-01", 999);
  fleet.removeRobot("omni-courier-01");
  expect(promoted.promoted.has("omni-courier-01")).toBe(false);
  expect(promoted.progress.has("omni-courier-01")).toBe(false);
  // Planted negative: selecting the same archetype preserves its live plan.
  fleet.step(1 / 30, cameraCommand(null, fleet.sim_time_s));
  const sameCount = traffic.timed("ackermann-tug-01").length;
  expect(sameCount).toBeGreaterThan(0);
  fleet.setRobotArchetype("ackermann-tug-01", "ackermann");
  expect(traffic.timed("ackermann-tug-01")).toHaveLength(sameCount);
});
