import { beforeAll, expect, test } from "bun:test";
import { Box3, Quaternion } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { manifestFromKitchenFiles, type KitchenAabb } from "./kitchen/lie_fleet";
import { visibleSolids } from "./kitchen/meal_contacts";
import { KitchenWalkMap, loadedRangeExit } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type FloorPoint } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { fittedRangeDeparture, type FittedCookware } from "./kitchen/range_withdrawal";
import { SpatialContactWorld, kitchenLocalPoseFromThreeMatrix, solidGap, vesselAgentDef, type RigidPose, type SolidShape } from "./kitchen/spatial_contacts";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

interface StoppedPan {
  name: string;
  stance: FloorPoint;
  from: RigidPose;
  to: RigidPose;
  part: number;
  wall: number;
  potZ: number;
  gap: number;
  seatedWithinMm?: number;
}

const scenes: StoppedPan[] = [
  {
    name: "trained 32 Hz hotel", stance: [13.768460295093021, 8.685437920215632],
    from: {p: [14.447836082147198, 8.9179304053814, .9811215535999378],
      q: [-.0031698335867156174, -.0076093092729528355, .018468830235296524, .9997954555193582]},
    to: {p: [14.44223033736895, 8.922784342135023, 1.0178709892102422],
      q: [-.023999736954769604, -.03997414275301999, .018237610257627684, .9987459487323861]},
    part: 6, wall: 280, potZ: .918, gap: .00074703158897637, seatedWithinMm: .001,
  },
  {
    // Tick 41187 predates both the grate fix and the open-loop handle (whose 10 mm crossbar sits 15 mm
    // below the former solid tab top at 0.233 m); replay at that recorded handle height (d6636bcb).
    name: "30 Hz ordinary browser hotel", stance: [13.736143220525758, 8.675769808203198],
    from: {p: [14.416443927464693, 8.904032840927623, .9682867771239085],
      q: [-.00146432896631421, -.004579644885676859, .017062381294278117, .9998428665235194]},
    to: {p: [14.408970268934926, 8.90808857205711, 1.020659316001698],
      q: [-.016669564177674193, -.04680818446517927, .01715151424533809, .998617516898383]},
    part: 2, wall: 280, potZ: .918 + .015, gap: .0007304109613045274,
  },
];
const yaw = -2.0510342851533115e-10, tolerance = .025, pan = "pasta-pan";
let world: SpatialContactWorld, props: MealProps, parts: SolidShape[], floor: KitchenWalkMap, parked: FittedCookware[];
let potSeat: RigidPose;
let seatedPot: ReturnType<SpatialContactWorld["fixtureSolids"]>;
let heightAboveGrate: number;

function placePastaPot(z: number) {
  world.detachVessel("stockpot-pasta", {p: [potSeat.p[0], potSeat.p[1], z], q: potSeat.q});
  parked = world.fixtureIds().flatMap(id => world.fixtureSolids(id).map(({solid, aabb: b}) => ({
    id, solid, min_m: [b[0]!, b[1]!, b[2]!], max_m: [b[3]!, b[4]!, b[5]!],
  })));
}

beforeAll(async () => {
  const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const site = await Bun.file(new URL("assets/commissary_catering_3200.site_metadata.json", dir)).json();
  const survey = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", dir)).json();
  const room = manifestFromKitchenFiles(site, survey);
  floor = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, .30, 1.85);
  const stations = mealStations(survey.fixtures);
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", dir)).arrayBuffer()});
  const batch = new KitchenMealService(stations, measureKitchenLab(thermal), "hybrid", "minestrone");
  props = await MealProps.load(stations, async id => (await loader.parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", dir)).arrayBuffer(), "")).scene);
  props.update(batch);
  world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  for (const id of ["stockpot-soup", "stockpot-pasta"]) {
    const pot = props.physical(batch).find(p => p.id === id)!.mesh;
    world.registerAgent(vesselAgentDef(id, [0, 0, 0], visibleSolids(pot)));
    const seat = kitchenLocalPoseFromThreeMatrix(pot.matrixWorld);
    world.detachVessel(id, seat);
    if (id === "stockpot-pasta") {
      // The captured stops predate the grate fix and open-loop handle lowering. Keep today's
      // fitted steel for comparison, then replay each stop against its recorded obstacle height.
      potSeat = seat;
      heightAboveGrate = seat.p[2] - stations.pasta.work[2];
      seatedPot = world.fixtureSolids("vessel:" + id);
    }
  }
  const beans = props.cargo.get("beans")!;
  world.registerAgent(vesselAgentDef("beans", [0, 0, 0], visibleSolids(beans)));
  // The independent range motor trace measured the parked bean carrier at this supported pose.
  world.detachVessel("beans", {p: [14.560816212, 8.563001745, .914716185], q: [0, 0, 0, 1]});
  placePastaPot(.918);
  parts = visibleSolids(props.cargo.get(pan)!);
  world.registerAgent(vesselAgentDef(pan, [0, 0, 0], parts));
});

function loadBounds(pose: RigidPose): KitchenAabb {
  const hotel = props.cargo.get(pan)!.clone(), axes = new Quaternion(Math.SQRT1_2, 0, 0, Math.SQRT1_2);
  hotel.position.set(pose.p[0], pose.p[2], -pose.p[1]);
  hotel.quaternion.copy(axes).invert().multiply(new Quaternion(...pose.q)).multiply(axes);
  const b = new Box3().setFromObject(hotel, true);
  return {id: pan, min_m: [b.min.x, -b.max.z, b.min.y], max_m: [b.max.x, -b.min.z, b.max.y]};
}

function shift(pose: RigidPose, dx: number, dy: number): RigidPose {
  return {p: [pose.p[0] + dx, pose.p[1] + dy, pose.p[2]], q: pose.q};
}

function sweep(from: RigidPose, to: RigidPose) {
  world.setAgentPose(pan, from);
  const move = {from, to};
  return world.resolve([{id: pan, root: move, links: {body: move}}]).agents.get(pan)!;
}

test("seating the pasta stockpot opens both recorded clearances while keeping the rim within 1 mm", () => {
  expect(heightAboveGrate).toBeCloseTo(0, 10);
  for (const {part, from, wall, gap, seatedWithinMm} of scenes) {
    const steel = seatedPot.find(s => s.shape === wall)!.solid;
    const seated = solidGap(parts[part]!, from, steel, null).gap;
    expect(seated).toBeGreaterThan(gap);
    if (seatedWithinMm !== undefined) expect(seated).toBeLessThan(seatedWithinMm);
    else expect(seated).toBeGreaterThan(.010);
  }
});

for (const scene of scenes) test(scene.name + " opens the fitted stockpot contact while retaining docking clearance", () => {
  placePastaPot(scene.potZ);
  const {stance, from: pose, to, part, wall, gap} = scene, load = loadBounds(pose);
  const piece = world.fixtureSolids("vessel:stockpot-pasta").find(s => s.shape === wall)!.solid;
  expect(solidGap(parts[part]!, pose, piece, null).gap).toBeCloseTo(gap, 10);
  const refused = sweep(pose, to);
  expect(refused.fraction).toBe(0);
  expect(refused.contacts.some(c => c.a.shape === part && c.b.fixture === "vessel:stockpot-pasta" && c.b.shape === wall)).toBe(true);
  expect(loadedRangeExit(stance, yaw, [.56, .46, .36, .25], load, parked, tolerance, floor)).toBeUndefined();
  const goal = fittedRangeDeparture({stance, yaw, load, pose, parts, parked, tolerance, floor});
  expect(goal).toBeDefined();
  if (!goal) throw Error("No fitted departure");
  const dx = goal[0] - stance[0], dy = goal[1] - stance[1], opened = shift(pose, dx, dy);
  expect(dy).toBeLessThan(-tolerance);
  expect(floor.clear(stance, goal)).toBe(true);
  expect(sweep(pose, opened).fraction).toBe(1);
  expect(solidGap(parts[part]!, opened, piece, null).gap).toBeGreaterThan(gap);
  // The toleranced destination of the first step also permits ordinary extraction.
  const back = loadedRangeExit(goal, yaw, [.36], loadBounds(opened), parked, tolerance, floor);
  expect(back).toBeDefined();
  if (!back) throw Error("Fitted waypoint left the carrier cornered");
  expect(sweep(opened, shift(opened, back[0] - goal[0], back[1] - goal[1])).fraction).toBe(1);
  const penetrated = shift(pose, 0, .0012);
  expect(solidGap(parts[part]!, penetrated, piece, null).gap).toBeLessThan(0);
  expect(fittedRangeDeparture({stance, yaw, load: loadBounds(penetrated), pose: penetrated, parts,
    parked, tolerance, floor})).toBeUndefined();
  console.log("MEASURED_RANGE_DEPARTURE " + JSON.stringify({name: scene.name, gap, pose, stance, goal, back, dx, dy}));
});

test("another parked object across the separating waypoint still closes the departure", () => {
  placePastaPot(scenes[0]!.potZ);
  const {stance, from: pose} = scenes[0]!, load = loadBounds(pose), rim = load.min_m[1] - .012;
  const blocker: FittedCookware = {
    id: "parked-carrier", min_m: [load.min_m[0] - .10, rim - .01, load.min_m[2]],
    max_m: [load.max_m[0] + .10, rim, load.max_m[2]],
    solid: {kind: "box",
      c: [(load.min_m[0] + load.max_m[0])/2, rim - .005, (load.min_m[2] + load.max_m[2])/2],
      half: [(load.max_m[0] - load.min_m[0])/2 + .10, .005, (load.max_m[2] - load.min_m[2])/2]},
  };
  expect(load.min_m[1] - blocker.max_m[1]).toBeCloseTo(.012, 12);
  expect(fittedRangeDeparture({stance, yaw, load, pose, parts, parked, tolerance, floor})).toBeDefined();
  expect(fittedRangeDeparture({stance, yaw, load, pose, parts, parked: [...parked, blocker], tolerance, floor})).toBeUndefined();
});

test("a stopped loaded wrist can take a straight backstep after the settled hotel clears the cookware", () => {
  placePastaPot(.918);
  // One cold 30 Hz shift, 2.133 s apart. The robot held its root while its wrist
  // settled relative to both the stockpot and the seated drain basket.
  const stance: FloorPoint = [13.748731734080204,8.672024687803315];
  const heading = -.002275910227533373, distances = [.56,.46,.36,.25];
  const stopped: RigidPose = {p:[14.42628053851662,8.916927673833383,.9897317905015459],
    q:[-.002553964322884572,-.009207665740433444,.02265384812356894,.9996977039700773]};
  const settled: RigidPose = {p:[14.436565700452366,8.860843073643899,.9625449612130496],
    q:[-.00030222941949753496,-.0015195541456656239,-.001749950554693124,.999997268639086]};
  const stockpot = world.fixtureSolids("vessel:stockpot-pasta").find(s => s.shape === 280)!.solid;
  expect(solidGap(parts[6]!, stopped, stockpot, null).gap).toBeCloseTo(.000684683476, 8);
  const seated = seatedPot.find(s => s.shape === 280)!.solid;
  const seatedGap = solidGap(parts[6]!, stopped, seated, null).gap;
  expect(seatedGap).toBeGreaterThan(.000684683476);
  expect(seatedGap).toBeLessThan(.001);
  expect(loadedRangeExit(stance,heading,distances,loadBounds(stopped),parked,tolerance,floor,world.skin)).toBeUndefined();
  const load = loadBounds(settled);
  expect(fittedRangeDeparture({stance,yaw:heading,load,pose:settled,parts,parked,tolerance,floor})).toBeUndefined();
  const goal = loadedRangeExit(stance,heading,distances,load,parked,tolerance,floor,world.skin);
  expect(goal?.[0]).toBeCloseTo(13.188733184414668, 8);
  expect(goal?.[1]).toBeCloseTo(8.673299196430456, 8);
  if (!goal) throw Error("No straight exit after the wrist settled");
  expect(sweep(settled,shift(settled,goal[0]-stance[0],goal[1]-stance[1])).fraction).toBe(1);

  // The path leads away from this face, but a wrist that has just hit another
  // fitting must still use a fitted separation while anything is in its skin.
  const x = load.max_m[0]+world.skin/2;
  const fitting: KitchenAabb = {id:"close-fitting", min_m:[x,load.min_m[1],load.min_m[2]],
    max_m:[x+.003,load.max_m[1],load.max_m[2]]};
  const near = [...parked,fitting];
  expect(loadedRangeExit(stance,heading,distances,load,near,tolerance,floor)).toEqual(goal);
  expect(loadedRangeExit(stance,heading,distances,load,near,tolerance,floor,world.skin)).toBeUndefined();
});
