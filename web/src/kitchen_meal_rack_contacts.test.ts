import { expect, test } from "bun:test";
import { Box3, CylinderGeometry, Mesh, Quaternion, Raycaster, Triangle, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type MealWorker } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { MealUtensil } from "./kitchen/meal_utensils";
import {
  kitchenLocalPoseFromThreeMatrix,
  type RigidPose,
  solidGap,
  type SolidShape,
  type Vec3,
} from "./kitchen/spatial_contacts";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url);
const asset = (path: string) => Bun.file(new URL(path, dir));
const loader = new GLTFLoader();
const model = async (path: string) => (await loader.parseAsync(await asset(path).arrayBuffer(), "")).scene;
const scene = await asset("assets/commissary_catering_3200.scene3d.v1.json").json();
const stations = mealStations(scene.fixtures);
const rig = parseStaffManifest(await asset("staff/staff_rig_manifest.json").json());
engine.initSync({ module: await asset("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const newProps = () => MealProps.load(stations, (id) => model("meal/" + id + ".glb"));
const asThree = (p: Vec3) => new Vector3(p[0], p[2], -p[1]);

function atJob(job: "knife" | "serve" | "produce" | "base" | "beans" | "dry") {
  const batch = new KitchenMealService(stations, lab, "human", "soup-and-broccoli");
  const cook: MealWorker = {
    id: "chef-prep",
    role: "cook",
    position: [0, 0],
    atDock: () => true,
    handReady: (a) => a.id !== job,
  };
  for (let s = 0; s < 12000; s++) {
    batch.advance(1, [cook]);
    const a = batch.assignments.get(cook.id);
    if (a?.id === job) return { batch, a };
  }
  throw new Error("Meal dispatcher did not reach " + job);
}

function clearance(a: SolidShape[], poseA: RigidPose | null, b: SolidShape[], poseB: RigidPose | null) {
  let gap = Infinity;
  for (const x of a) for (const y of b) gap = Math.min(gap, solidGap(x, poseA, y, poseB).gap);
  return gap;
}

for (const job of ["knife", "serve"] as const) {
  test(
    "a P50 grasps, lifts and lowers the catalog " + (job === "knife" ? "chef knife" : "ladle") +
      " at its physical rack in the original commissary",
    async () => {
      const { batch, a } = atJob(job), props = await newProps();
      props.update(batch);
      const contacts = new ServiceContacts(await model("assets/commissary_catering_3200.glb"));
      const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(undefined, "service");
      fleet.startServiceShift("human");
      const packet = fleet.snapshot(), crew = new KitchenStaffCrew(rig), dt = 1 / 30;
      const plan = props.tools.plan(batch, a)!, id = plan.toolId, park = plan.target.clone();
      const mesh = props.physical(batch).find((p) => p.id === id)!.mesh;
      const rack = props.physical(batch).find((p) => p.id === id + "-rest")!.mesh;
      const metal = visibleSolids(mesh),
        rails = visibleSolids(rack),
        rackPose = kitchenLocalPoseFromThreeMatrix(rack.matrixWorld);
      const tableId = job === "knife" ? "preptable-prep-3" : stations.pass.fixture;
      const fixture = scene.fixtures.find((f: { fixture_id: string }) =>
        f.fixture_id === tableId
      ).world_aabb_m;
      const goal = { x: plan.stancePoint.x, y: fixture.min_m[1] - 0.315, yaw: stations[a.station].yaw };
      let seq = 0, carriedFrames = 0;
      function move(point: Vector3, arrived: (hand: Vector3) => boolean, observe = false) {
        crew.dispatch({
          staff_id: a.worker,
          preset: "p50",
          seq: ++seq,
          ...(seq === 1 ? { at: goal } : {}),
          goal,
          activity: "prep",
          gesture: "touch",
          work_point: { x: point.x, y: -point.z, z: point.y },
        });
        for (let i = 0; i < 100; i++) {
          const motions = crew.propose(dt), physical = props.physical(batch, motions);
          contacts.resolve(
            cad,
            packet,
            packet,
            motions,
            () => {},
            physical,
            new Map([[a.worker, id]]),
            dt,
            [],
            undefined,
            {
              pose: (worker, fraction) => crew.previewFraction(worker, fraction),
              physical: (people) => props.physical(batch, people),
            },
          );
          const accepted = contacts.last!.agents.get(a.worker)!;
          if (accepted.carried[id]) {
            props.accept(id, accepted.carried[id]!);
            carriedFrames++;
            const support = contacts.world.restingSupport(id, accepted.carried[id]!, "vessel:" + id + "-rest", 0.002, 0.88);
            expect(contacts.supportsPlacement(id, a.worker, "vessel:" + id + "-rest")).toBe(support !== null);
          }
          crew.commitFraction(a.worker, accepted.fraction);
          const f = crew.frames()[0]!, hand = asThree(f.sockets.pinch_grip_R);
          if (observe) props.tools.observe(batch, a, f);
          if (arrived(hand)) return;
        }
        throw new Error(
          id + " failed to reach " + point.toArray() + "; contacts " +
            JSON.stringify(contacts.last?.contacts),
        );
      }
      const initialGap = clearance(metal, kitchenLocalPoseFromThreeMatrix(mesh.matrixWorld), rails, rackPose);
      expect(initialGap).toBeGreaterThan(-0.002);
      expect(initialGap).toBeLessThan(0.0016);
      const high = park.clone();
      high.y += 0.14;
      const near = (p: Vector3, r = 0.025) => (hand: Vector3) => hand.distanceTo(p) < r;
      const approach = new Vector3(goal.x, high.y, -goal.y - 0.20);
      move(approach, near(approach));
      move(high, near(high));
      move(park, () => Boolean(props.tools.plan(batch, a)?.held), true);
      const grip = mesh.getWorldPosition(new Vector3()),
        hand = asThree(crew.frames()[0]!.sockets.pinch_grip_R);
      expect(hand.distanceTo(grip)).toBeLessThanOrEqual(0.018);
      expect(props.physical(batch).find((p) => p.id === id)?.holder).toBe(a.worker);
      // Command an independent vertical return while maintaining custody, as when placing a clean implement
      // back without preparing a serving. Every intermediate metal pose must be returned by ServiceContacts.
      move(high, near(high, 0.015));
      expect(mesh.getWorldPosition(new Vector3()).y - park.y).toBeGreaterThan(0.12);
      expect(contacts.supportsPlacement(id, a.worker, "vessel:" + id + "-rest")).toBe(false);
      expect(clearance(metal, kitchenLocalPoseFromThreeMatrix(mesh.matrixWorld), rails, rackPose))
        .toBeGreaterThan(0.09);
      move(park, () => mesh.getWorldPosition(new Vector3()).distanceTo(park) < 0.004);
      const seated = clearance(metal, kitchenLocalPoseFromThreeMatrix(mesh.matrixWorld), rails, rackPose);
      expect(seated).toBeGreaterThan(-0.002);
      expect(seated).toBeLessThan(0.002);
      expect(contacts.supportsPlacement(id, a.worker, "vessel:" + id + "-rest")).toBe(true);
      expect(carriedFrames).toBeGreaterThan(4);
      expect(contacts.last!.stats.staticSolids).toBeGreaterThan(1000);
    },
  );
}

test("stockpots and the opened hotel pans admit a ladle through their original rims and retain a solid floor", async () => {
  const { batch } = atJob("serve"), props = await newProps();
  props.update(batch);
  const spoon = await MealUtensil.load("ladle", (id) => model("meal/" + id + ".glb")),
    metal = visibleSolids(spoon.mesh);
  const turn = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), 1.4);
  const insertion: RigidPose = { p: [0, 0, 0], q: [turn.x, -turn.z, turn.y, turn.w] };
  for (
    const [id, depths] of [
      ["stockpot-soup", [0.050, 0.105, 0.180, 0.230]],
      ["stockpot-pasta", [0.050, 0.100, 0.135, 0.165]],
      ["soup-pan", [0.026, 0.052, 0.085]],
      ["pasta-pan", [0.026, 0.052, 0.085]],
      ["side-pan", [0.026, 0.045]],
    ] as const
  ) {
    const mesh = props.physical(batch).find((p) => p.id === id)!.mesh, solids = visibleSolids(mesh);
    const gap = (center: Vec3, r: number) =>
      clearance([{ kind: "sphere", c: center, r }], null, solids, null);
    expect(gap([0, 0, 0.003], 0.007), id + " floor").toBeLessThan(-0.002);
    for (const z of depths) expect(gap([0, 0, z], 0.007), id + " interior at " + z).toBeGreaterThan(0.012);
    // Lower the entire original eight-ounce ladle at a steep angle into the open centre. The small probe
    // above locates each steel wall independently; this pass exercises the bowl and the full handle together.
    const insert = (height: number) => {
      const p = spoon.pinchForWorkPoint(new Vector3(0, height, 0), insertion, new Vector3());
      return clearance(metal, { p: [p.x, -p.z, p.y], q: insertion.q }, solids, null);
    };
    expect(insert(0.09), id + " admits metal bowl and handle").toBeGreaterThan(0.016);
    expect(insert(0.04), id + " stops the same ladle on the floor").toBeLessThan(-0.005);
    if (id.startsWith("stockpot")) {
      const catalogDisks: Mesh[] = [];
      mesh.traverse((n) => {
        if (n instanceof Mesh && ["liquid_water_clear", "foam_bikerman_white"].includes(n.material.name)) {
          catalogDisks.push(n);
        }
      });
      expect(catalogDisks).toHaveLength(2);
      expect(catalogDisks.every((d) => !d.visible && d.userData.liquid)).toBe(true);
    }
  }
});

test("the 154 mm cook bail clears the original robot pickup and both grips follow the true cooler and sink seats", async () => {
  const { batch, a } = atJob("produce"), props = await newProps();
  const fixtures = await model("assets/commissary_catering_3200.glb");
  const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  installEquipmentContacts(fixtures, scene, await model("fixtures/equipment_contacts.glb"));
  props.rinse.fitSink(fixtures.getObjectByName("fx_" + stations.sink.fixture.replaceAll("-", "_"))!);
  for (const destination of ["cooler", "sink"] as const) {
    batch.lots.produce.at = destination;
    batch.rinseValveOpen = destination === "sink";
    props.update(batch);
    const task = {
      ...a,
      station: destination,
      phase: destination === "cooler" ? "collect" as const : "deliver" as const,
    };
    const tray = props.cargo.get("produce")!, pose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
    const metal = visibleSolids(tray), high = props.cargoGripWorld("produce", new Vector3(), "cook")!;
    const cookTarget = props.targetFor(batch, task, new Vector3(), "cook");
    const low = props.targetFor(batch, task, new Vector3(), "humanoid");
    // Pickup uses the actual bail. On delivery the cook aims 4.5 mm
    // farther along the counter away from the paddle than the robot.
    const yaw = stations.sink.yaw;
    const offset = new Vector3(Math.sin(yaw), 0, Math.cos(yaw)).multiplyScalar(destination === "sink" ? -.0045 : 0);
    expect(cookTarget.distanceTo(high.clone().add(offset))).toBeLessThan(1e-9);
    expect(low.distanceTo(props.cargoGripWorld("produce", new Vector3())!)).toBeLessThan(1e-9);
    // The pitched sink keeps the two bars at the same offsets in pan space.
    const cookBail = tray.worldToLocal(high.clone()), robotBar = tray.worldToLocal(low.clone());
    expect(robotBar.distanceTo(new Vector3(0,.132,0))).toBeLessThan(1e-9);
    const originalRimZ = .1585;
    expect(cookBail.distanceTo(new Vector3(.027,.154,originalRimZ + .05))).toBeLessThan(1e-9);
    const welds = tray.children.filter(n => n.name === "welded bail support");
    expect(welds).toHaveLength(2);
    const ends = welds.map(tube => {
      if (!(tube instanceof Mesh && tube.geometry instanceof CylinderGeometry)) throw new Error("Missing cylindrical cook-bail weld");
      return [-1, 1].map(sign => tray.worldToLocal(tube.localToWorld(new Vector3(0, sign * tube.geometry.parameters.height / 2, 0))));
    });
    const foot = ends[0]![0]!;
    expect(foot.y).toBeCloseTo(.037, 8);
    expect(foot.z).toBeCloseTo(originalRimZ, 8);
    expect(ends[0]![1]!.distanceTo(ends[1]![0]!)).toBeLessThan(1e-8);
    expect(ends[1]![1]!.distanceTo(cookBail)).toBeCloseTo(.006, 8);
    expect(cookBail.distanceTo(robotBar)).toBeGreaterThan(.16);
    for (const v of [high, low]) {
      const witness: SolidShape = { kind: "sphere", c: [v.x, -v.z, v.y], r: 0.002 };
      expect(clearance([witness], null, metal, pose)).toBeLessThan(-0.001);
    }
    // A vertical descent would strike the new permanent yoke. The actual
    // hand approaches its free end along the axis of the round bar.
    const blockedAbove = tray.localToWorld(robotBar.clone().add(new Vector3(0,.022,0)));
    const blocked: SolidShape = {kind:"sphere",c:[blockedAbove.x,-blockedAbove.z,blockedAbove.y],r:.023};
    expect(clearance([blocked],null,metal,pose)).toBeLessThan(0);
    const open = tray.localToWorld(robotBar.clone().add(new Vector3(0,0,-.128)));
    const approach: SolidShape = { kind: "sphere", c: [open.x,-open.z,open.y], r: 0.023 };
    expect(clearance([approach], null, metal, pose)).toBeGreaterThan(0.027);
    const wall = tray.getObjectByName("prep-board-insert")!.parent!;
    const assembly = [wall, ...welds, tray.getObjectByName("cook bail")!];
    for (let i = 1; i < assembly.length; i++) {
      const a = assembly[i - 1]!, b = assembly[i]!;
      expect(clearance(visibleSolids(a), kitchenLocalPoseFromThreeMatrix(a.matrixWorld),
        visibleSolids(b), kitchenLocalPoseFromThreeMatrix(b.matrixWorld))).toBeLessThan(.001);
    }
    if (destination === "sink") {
      expect(props.rinseCoverage()).toBe(1);
      tray.position.add(offset);
      tray.updateWorldMatrix(true, true);
      expect(cookTarget.distanceTo(props.cargoGripWorld("produce", new Vector3(), "cook")!)).toBeLessThan(1e-9);
      expect(props.rinseCoverage()).toBe(1);
      tray.position.add(offset);
      tray.updateWorldMatrix(true, true);
      expect(props.rinseCoverage()).toBeLessThan(1);
    }
  }
});

test("all pantry trays give cooks 72 mm more wrist clearance and preserve the dog's original pickup on the real range", async () => {
  const props = await newProps();
  for (const job of ["base", "beans", "dry"] as const) {
    const { batch, a } = atJob(job), id = batch.cargo(job)!;
    const tray = props.cargo.get(id)!;
    for (const station of ["pantry", job === "dry" ? "pasta" : "soup"] as const) {
      batch.lots[id].at = station;
      props.update(batch);
      const task = { ...a, station, phase: station === "pantry" ? "collect" as const : "deliver" as const };
      const high = props.targetFor(batch, task, new Vector3(), "cook"),
        low = props.targetFor(batch, task, new Vector3(), "arm-dog");
      const origin = tray.getWorldPosition(new Vector3()),
        pose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld),
        metal = visibleSolids(tray);
      expect(high.y - origin.y).toBeCloseTo(0.154, 8);
      expect(low.y - origin.y).toBeCloseTo(0.082, 8);
      expect(high.distanceTo(props.cargoGripWorld(id, new Vector3(), "cook")!)).toBeLessThan(1e-8);
      expect(low.distanceTo(props.cargoGripWorld(id, new Vector3(), "arm-dog")!)).toBeLessThan(1e-8);
      for (const point of [high, low]) {
        expect(clearance([{ kind: "sphere", c: [point.x, -point.z, point.y], r: 0.002 }], null, metal, pose))
          .toBeLessThan(-0.001);
      }
      expect(clearance([{ kind: "sphere", c: [low.x, -low.z, high.y], r: 0.023 }], null, metal, pose))
        .toBeGreaterThan(0.023);
      if (station !== "pantry") {
        // The observed P95 hand capsule at the low bar went 28 mm below the range plane.
        // Even that 110 mm hand offset now remains above the supporting grate.
        expect(high.y - 0.110 - origin.y).toBeGreaterThan(0.040);
        const pot = props.physical(batch).find((p) => p.id === "stockpot-" + station)!.mesh;
        expect(clearance(metal, pose, visibleSolids(pot), kitchenLocalPoseFromThreeMatrix(pot.matrixWorld)))
          .toBeGreaterThan(0.012);
      }
    }
  }
});

test("the bean tray's descent past the neighboring rolled hotel requires a precise lateral approach", async () => {
  const { batch } = atJob("beans"), props = await newProps();
  batch.lots.beans.at = "soup";
  batch.lots.beans.holder = null;
  props.update(batch);
  const tray = props.cargo.get("beans")!, hotel = props.cargo.get("pasta-pan")!;
  const beanSteel = visibleSolids(tray), hotelSteel = visibleSolids(hotel);
  const trayPose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
  const hotelPose = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld);
  const lipHeight = new Box3().setFromObject(hotel).max.y;
  // Sample where the moving tray base passes through the height of the four-millimetre lip.
  const sideGap = (towardHotelM: number) => clearance(beanSteel, {
    p: [trayPose.p[0], trayPose.p[1] + towardHotelM, lipHeight - .002], q: trayPose.q,
  }, hotelSteel, hotelPose);
  expect(sideGap(0)).toBeGreaterThan(.017);
  expect(sideGap(.008)).toBeGreaterThan(.009);
  expect(sideGap(.065)).toBeLessThan(-.001);
});

test("the pass supports every broccoli bowl and the ladle stand outside the original prep board, knife and serving pans", async () => {
  const props = await newProps(),
    batch = new KitchenMealService(stations, lab, "human", "soup-and-broccoli", "pass");
  props.update(batch);
  const full = await model("assets/commissary_catering_3200.glb");
  full.updateMatrixWorld(true);
  const roomShapes = ["board_prep_2", "knife_prep_2"].map((id) => full.getObjectByName("fx_" + id)!);
  const pans = ["soup-pan", "pasta-pan", "side-pan"].map((id) =>
    props.physical(batch).find((p) => p.id === id)!.mesh
  );
  function support(x: number, z: number) {
    const ref = new Raycaster(new Vector3(x, 1.12, z), new Vector3(0, -1, 0)).intersectObject(full, true)[0]!;
    expect(ref.object.name).toBe("fx_preptable_prep_4");
    return ref.point.y;
  }
  const bowls = props.physical(batch).filter((p) => p.id.startsWith("broccoli-bowl-")).map((p) => p.mesh);
  expect(bowls).toHaveLength(5);
  for (const [i, bowl] of bowls.entries()) {
    const p = bowl.getWorldPosition(new Vector3()),
      solids = visibleSolids(bowl),
      pose = kitchenLocalPoseFromThreeMatrix(bowl.matrixWorld);
    for (const x of [-0.029, 0.029]) {
      for (const z of [-0.029, 0.029]) expect(p.y).toBeCloseTo(support(p.x + x, p.z + z), 5);
    }
    for (const other of [...roomShapes, ...pans, ...bowls.slice(i + 1)]) {
      expect(
        clearance(solids, pose, visibleSolids(other), kitchenLocalPoseFromThreeMatrix(other.matrixWorld)),
      ).toBeGreaterThan(0.001);
    }
  }
  const shoe = props.physical(batch).find((p) => p.id === "service-ladle-rest")!.mesh.getObjectByName(
    "counter shoe",
  )!;
  const bounds = new Box3().setFromObject(shoe, true);
  const tableBounds = new Box3().setFromObject(full.getObjectByName("fx_preptable_prep_4")!, true);
  const boardBounds = new Box3().setFromObject(roomShapes[0]!, true);
  expect(bounds.min.x - tableBounds.min.x).toBeGreaterThan(0.06);
  expect(boardBounds.min.x - bounds.max.x).toBeGreaterThan(0.06);
  for (const x of [bounds.min.x + 0.001, bounds.max.x - 0.001]) {
    for (const z of [bounds.min.z + 0.001, bounds.max.z - 0.001]) {
      expect(bounds.min.y).toBeCloseTo(support(x, z), 5);
    }
  }
});

test("the weighed produce and handling bar leave the brush and both knife supports clear on the board approach", async () => {
  const { batch } = atJob("knife"), props = await newProps();
  props.update(batch);
  const produce = props.cargo.get("produce")!;
  const parts = props.physical(batch).filter((p) =>
    p.id === "prep-knife" || p.id === "prep-knife-rest" || p.id === "board-brush"
  );
  expect(parts).toHaveLength(3);
  const table =
    scene.fixtures.find((f: { fixture_id: string }) => f.fixture_id === "preptable-prep-3").world_aabb_m;
  const steel = parts.find((p) => p.id === "board-brush")!.mesh.getObjectByName("brush drainer")!;
  expect(new Box3().setFromObject(steel, true).min.y).toBeCloseTo(table.max_m[2], 5);
  // Actual pre-setdown pose from the live hybrid transfer, including its accepted tray yaw.
  const captured: RigidPose = { p: [1.687955, 13.930436, 1.029301], q: [0, 0, -0.794681, -0.607027] };
  const seat = kitchenLocalPoseFromThreeMatrix(produce.matrixWorld), tray = visibleSolids(produce);
  for (const p of parts) {
    for (const pose of [captured, seat]) {
      const separation = clearance(
        tray,
        pose,
        visibleSolids(p.mesh),
        kitchenLocalPoseFromThreeMatrix(p.mesh.matrixWorld),
      );
      expect(separation, p.id + " beside the produce").toBeGreaterThan(0.06);
    }
  }
});

test("the dry-pasta tray is fully in bounds and balanced on the outer grate in a separate lane from the beans", async () => {
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone"), props = await newProps();
  batch.lots["dry-pasta"].at = "pasta";
  batch.lots.beans.at = "soup";
  props.update(batch);
  const dry = props.cargo.get("dry-pasta")!, beans = props.cargo.get("beans")!;
  const stove = (await model("assets/commissary_catering_3200.glb")).getObjectByName("fx_range_6b_2")!;
  stove.updateWorldMatrix(true, true);
  const food = dry.getWorldPosition(new Vector3());
  expect(beans.getWorldPosition(new Vector3()).z - food.z).toBeCloseTo(0.970, 5);
  const bounds =
    scene.fixtures.find((f: { fixture_id: string }) => f.fixture_id === stations.pasta.fixture).world_aabb_m;
  const sample = new Vector3(), down = new Vector3(0, -1, 0);
  for (const x of [-0.149, 0.149]) {
    for (const z of [-0.109, 0.109]) {
      dry.localToWorld(sample.set(x, 0.012, z));
      expect(-sample.z).toBeGreaterThan(bounds.min_m[1]);
      expect(-sample.z).toBeLessThan(bounds.max_m[1]);
    }
  }
  // Sample three points on the open spider grate's rails under the tray and verify their
  // support polygon contains the centred carton.
  const points = [[-0.057, -0.048], [-0.057, 0.022], [0.119, 0.049]].map(([dx, dy]) => {
    sample.set(food.x + dx!, food.y + 0.022, food.z - dy!);
    const hit = new Raycaster(sample, down, 0, 0.045).intersectObject(stove, true)[0];
    expect(hit?.point.y).toBeCloseTo(stations.pasta.work[2], 3);
    return new Vector3(sample.x, 0, sample.z);
  });
  expect(new Triangle(points[0], points[1], points[2]).containsPoint(new Vector3(food.x, 0, food.z))).toBe(
    true,
  );
  const pot = props.physical(batch).find((p) => p.id === "stockpot-pasta")!.mesh;
  expect(
    clearance(
      visibleSolids(dry),
      kitchenLocalPoseFromThreeMatrix(dry.matrixWorld),
      visibleSolids(pot),
      kitchenLocalPoseFromThreeMatrix(pot.matrixWorld),
    ),
  ).toBeGreaterThan(0.06);
});

test("the original griddle supports the entire soup hotel while both grocery trays stay on the range", async () => {
  const batch = new KitchenMealService(stations, lab, "human"), props = await newProps();
  batch.lots.base.at = batch.lots.beans.at = "soup";
  props.update(batch);
  const vessels = props.physical(batch), hotel = vessels.find((p) => p.id === "soup-pan")!.mesh;
  const room = await model("assets/commissary_catering_3200.glb");
  room.updateMatrixWorld(true);
  // Include a few millimetres beyond the measured 325 × 265 mm flange.
  for (const dx of [-0.166, -0.083, 0, 0.083, 0.166]) {
    for (const dz of [-0.139, -0.07, 0, 0.07, 0.139]) {
      const floor = hotel.localToWorld(new Vector3(dx, 0, dz));
      const hit = new Raycaster(floor.clone().add(new Vector3(0, 0.022, 0)), new Vector3(0, -1, 0), 0, 0.027)
        .intersectObject(room, true)[0];
      expect(hit?.object.name).toBe("asset_nsf_griddle_48_mesh_1");
      expect(hit!.point.y).toBeCloseTo(floor.y, 6);
    }
  }
  const panShapes = visibleSolids(hotel), pose = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld);
  const filler = vessels.find(p => p.id === "soup-addition-water-valve")!.mesh;
  expect(panShapes).toHaveLength(9);
  expect(hotel.getObjectByName("meal_grip")).toBeUndefined();
  expect(clearance(panShapes, pose, visibleSolids(filler), kitchenLocalPoseFromThreeMatrix(filler.matrixWorld)))
    .toBeGreaterThan(0.020);
  const ladleStand = vessels.find((p) => p.id === "deep-stockpot-ladle-rest")!.mesh;
  const standOrigin = ladleStand.getWorldPosition(new Vector3());
  const standHit =
    new Raycaster(standOrigin.clone().add(new Vector3(0, .024, 0)), new Vector3(0, -1, 0), 0, .033)
      .intersectObject(room, true)[0];
  expect(standHit?.object.name).toBe("asset_nsf_griddle_48_mesh_1");
  expect(standHit!.point.y).toBeCloseTo(standOrigin.y, 5);
  for (const id of ["base", "beans", "stockpot-soup"]) {
    const body = vessels.find((p) => p.id === id)!.mesh;
    expect(clearance(panShapes, pose, visibleSolids(body), kitchenLocalPoseFromThreeMatrix(body.matrixWorld)))
      .toBeGreaterThan(0.05);
  }
  const food = hotel.getObjectByName("soup-serving-surface")!, level = () => food.position.y + 0.0005;
  expect(food.visible).toBe(false);
  batch.lots["soup-pan"].kg = 3;
  props.update(batch);
  expect(level()).toBeCloseTo(0.003 + 0.003 / (0.289 * 0.229), 6);
  batch.lots["soup-pan"].kg = 6;
  props.update(batch);
  expect(level()).toBeCloseTo(0.003 + 0.006 / (0.289 * 0.229), 6);
});
