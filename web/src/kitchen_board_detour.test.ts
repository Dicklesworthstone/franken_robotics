import {beforeAll, expect, test} from "bun:test";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {ARCHETYPE_CATALOG} from "./kitchen/frankensim_physics";
import {KitchenStaffCrew, parseStaffManifest} from "./kitchen/kitchen_staff";
import {manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {visibleSolids} from "./kitchen/meal_contacts";
import {KitchenWalkMap} from "./kitchen/meal_navigation";
import {MealProps} from "./kitchen/meal_props";
import {mealStations, type FloorPoint} from "./kitchen/meal_service";
import {convexHull, MealTraffic, solidsFootprint, staffTrafficAgent, TRAFFIC_STALL_S, type TrafficAgent} from "./kitchen/meal_traffic";
import {planarPose, robotEnvelopeAgent, type RigidPose} from "./kitchen/spatial_contacts";

const id = "optimus-01";
const start: FloorPoint = [6.159585, 13.003447], board: FloorPoint = [1.895, 13.243539];
const yaw = 2.647676;
// Accepted pose of the washed vegetable bin at 273.733 s of the browser shift.
const load: RigidPose = {p:[5.567054,13.301447,.977479], q:[-.000317621,-.000886774,.941612001,.336698608]};
const base = robotEnvelopeAgent(id, ARCHETYPE_CATALOG.optimus!).links[0]!.shapes;
let room: ReturnType<typeof manifestFromKitchenFiles>;
let cook: TrafficAgent, bin: ReturnType<typeof visibleSolids>;

beforeAll(async () => {
  const asset = (name: string) => Bun.file(new URL("../static/kitchen/" + name, import.meta.url));
  const facility = "assets/commissary_catering_3200";
  const [scene, metadata, staff] = await Promise.all([
    asset(facility + ".scene3d.v1.json").json(), asset(facility + ".site_metadata.json").json(),
    asset("staff/staff_rig_manifest.json").json(),
  ]);
  room = manifestFromKitchenFiles(metadata, scene);
  const loader = new GLTFLoader();
  const props = await MealProps.load(mealStations(scene.fixtures), async name =>
    (await loader.parseAsync(await asset("meal/" + name + ".glb").arrayBuffer(), "")).scene);
  bin = visibleSolids(props.cargo.get("produce")!);
  const crew = new KitchenStaffCrew(parseStaffManifest(staff));
  const at = {x:3.904033, y:13.047373, yaw:3.032730};
  crew.dispatch({staff_id:"chef-prep", seq:1, preset:"p50", at, goal:at, activity:"walk"});
  cook = staffTrafficAgent(crew.frames()[0]!, "working");
});

function carrier(position: FloorPoint): TrafficAgent {
  const [x, y] = position;
  const pose = planarPose(x, y, yaw);
  const binPose: RigidPose = {q:load.q, p:[load.p[0]+x-start[0], load.p[1]+y-start[1], load.p[2]]};
  const robotHull = solidsFootprint(base.map(shape => ({shape,pose})));
  const loadHull = solidsFootprint(bin.map(shape => ({shape,pose:binPose})));
  return {id, kind:"robot", position, yaw, activity:"crossing", carrying_kg:2.22461372,
    footprint:convexHull([...robotHull, ...loadHull])};
}

function boardDetour() {
  const map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, .30, 1.85);
  const traffic = new MealTraffic(map, room.room_width_m, room.room_depth_m);
  traffic.observe(0, [carrier(start), cook]);
  return {traffic, plan:traffic.plan(id, start, board)};
}

test("the loaded board carrier keeps its detour while walking the outgoing side of the prep table", () => {
  const {traffic, plan} = boardDetour();
  expect(plan.route.length).toBeGreaterThanOrEqual(4);
  expect(plan.route[1]![1] - start[1]).toBeGreaterThan(1.2);
  let from = start;
  const dt = .2, speed = .20;
  for (const [i, corner] of plan.route.entries()) {
    const steps = Math.ceil(Math.hypot(corner[0]-from[0], corner[1]-from[1]) / (speed*dt));
    for (let k = 1; k <= steps; k++) {
      const p: FloorPoint = [from[0]+(corner[0]-from[0])*k/steps, from[1]+(corner[1]-from[1])*k/steps];
      traffic.observe(dt, [carrier(p), cook]);
      expect(traffic.revision(id), `corner ${i} at (${p[0].toFixed(3)}, ${p[1].toFixed(3)})`).toBe(plan.revision);
    }
    from = corner;
  }
});

test("a loaded board carrier stationary at the same turn still requests a fresh route", () => {
  const {traffic, plan} = boardDetour();
  const stopped = carrier(plan.route[0]!);
  for (let t = 0; t < 2*TRAFFIC_STALL_S; t += .2) traffic.observe(.2, [stopped, cook]);
  expect(traffic.events.some(e => e.id === id && e.reason === "stalled")).toBe(true);
  expect(traffic.revision(id)).toBeGreaterThan(plan.revision);
});
