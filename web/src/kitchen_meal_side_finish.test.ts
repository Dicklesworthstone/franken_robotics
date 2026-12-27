import { expect, test } from "bun:test";
import { Box3, Group, Mesh, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { fitBroccoliCombi } from "./kitchen/meal_combi";
import { KitchenMealService, type MealAssignment, mealStations } from "./kitchen/meal_service";
import { lemonBroccoliRecipe as recipe } from "./kitchen/meal_side";
import { broccoliCargoMesh } from "./kitchen/meal_side_props";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { MealProps } from "./kitchen/meal_props";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url), file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader(),
  load = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const spec = await file("assets/commissary_catering_3200.scene3d.v1.json").json(),
  stations = mealStations(spec.fixtures);
const manifest = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  spec,
);
const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, s: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);
const walk = new KitchenWalkMap(
  manifest.room_width_m,
  manifest.room_depth_m,
  manifest.static_aabbs,
  .30,
  1.85,
);

test("the original combi door closes its cavity, its three insulated walls stop rays and the steamer holes pass water", async () => {
  const full = await load("assets/commissary_catering_3200.glb");
  fitBroccoliCombi(full);
  fitBroccoliCombi(full);
  const oven = full.getObjectByName("fx_combi_rollin_1")!,
    door = oven.getObjectByName("fx_combi_rollin_1_cavity_door")!;
  // The P95 pasta cook's inactive hand sweeps the original aisle on the latch side.
  // The permanent dressing hardware must not project into that volume at any height.
  const bounds =
    spec.fixtures.find((f: { fixture_id: string }) => f.fixture_id === "combi-rollin-1").world_aabb_m;
  for (const child of oven.children.filter((c) => c.name.startsWith("combi "))) {
    const b = new Box3().setFromObject(child, true);
    expect(b.min.x, child.name).toBeGreaterThanOrEqual(bounds.min_m[0] - 0.00001);
    expect(-b.max.z, child.name).toBeGreaterThanOrEqual(bounds.min_m[1] - 0.00001);
    expect(-b.min.z, child.name).toBeLessThanOrEqual(bounds.max_m[1] + 0.00001);
  }
  const ray = (p: Vector3, d: Vector3, far = 2) => new Raycaster(p, d, 0, far).intersectObject(oven, true)[0];
  const outside = new Vector3(14.07, 1.19, -10.35), inward = new Vector3(1, 0, 0);
  expect(ray(outside, inward, 0.84)?.object.name).toContain("cavity_door");
  door.rotation.y -= 1.5;
  full.updateMatrixWorld(true);
  expect(ray(outside, inward, 0.83)).toBeUndefined();
  const inside = new Vector3(14.69, 1.19, -10.35);
  expect(ray(inside, inward)?.object.name).toBe("combi insulated back wall");
  expect(ray(inside, new Vector3(0, 0, -1))?.object.name).toBe("combi insulated left wall");
  expect(ray(inside, new Vector3(0, 0, 1))?.object.name).toBe("combi insulated control-side wall");
  const pan = broccoliCargoMesh("broccoli-stock"), shell = pan.getObjectByName("hotel-pan") as Mesh;
  const holes = shell.geometry.userData.perforations as Vector3[];
  expect(holes).toHaveLength(80);
  for (const opening of holes) {
    const hit = new Raycaster(opening.clone().setY(0.019), new Vector3(0, -1, 0), 0, .025).intersectObject(
      shell,
    );
    expect(hit).toHaveLength(0);
  }
  expect(recipe.perforationM).toBeCloseTo(0.00396875, 9);
});

function steamBatch(b: KitchenMealService) {
  for (const id of ["broccoli-stock", "lemon-wash", "lemon-dressing"] as const) {
    expect(b.side.pickup(id)).toBe(true);
    expect(b.side.complete(id)).toBe(true);
    b.completed.add(id);
  }
  while (!b.side.ready("broccoli-finish")) b.side.advance(1);
  b.lots["broccoli-stock"].at = "in-pot";
  b.lots["side-dressing"].at = "combi";
  b.lots["side-dressing"].kg = b.side.cargoKg("side-dressing");
}

test("cooked stock and elapsed time cannot complete a measured finish or create missing dressing", () => {
  const b = new KitchenMealService(stations, lab, "human", "soup-and-broccoli");
  steamBatch(b);
  const zero = {
    drainedKg: 0,
    juiceIntoPanKg: 0,
    margarineIntoPanKg: 0,
    juiceSpilledKg: 0,
    margarineSpilledKg: 0,
    juiceAirborneKg: 0,
    margarineAirborneKg: 0,
    complete: false,
  };
  expect(b.side.receiveFinish({ ...zero, complete: true })).toBe(false);
  expect(b.side.receiveFinish(zero)).toBe(true);
  const heat = b.side.steamHeatJ, drain = b.side.drainableKg;
  for (let i = 0; i < 12; i++) b.side.advance(30);
  expect(b.side.steamHeatJ).toBe(heat);
  expect(b.side.drainableKg).toBe(drain);
  expect(b.side.complete("broccoli-finish")).toBe(false);
  const half = { ...zero, drainedKg: drain / 2, juiceAirborneKg: recipe.juiceKg / 4 };
  expect(b.side.receiveFinish(half)).toBe(true);
  expect(b.side.receiveFinish(half)).toBe(true);
  expect(b.side.receiveFinish({ ...half, drainedKg: 0 })).toBe(false);
  expect(b.side.receiveFinish({ ...half, juiceAirborneKg: 0 })).toBe(false);
  expect(b.side.receiveFinish({ ...half, margarineIntoPanKg: recipe.margarineKg + .001 })).toBe(false);
  expect(b.side.massBalance().residualKg).toBeCloseTo(0, 11);
});
for (
  const [preset, rejection] of [["p50", ""], ["p95", ""], ["p50", "shelf"], ["p95", "missing pan"]] as const
) {
  test(
    rejection
      ? rejection + " withholds the broccoli receipt and conserves each ingredient"
      : "the " + preset +
        " cook drains the physical steaming tray and coats 25 portions with both measured half cups",
    async () => {
      const full = await load("assets/commissary_catering_3200.glb"),
        scene = new Scene(),
        r = spec.room_shell;
      const moving = createKitchenMovers(full, spec),
        contacts = new ServiceContacts(
          full,
          moving,
          addRichKitchenProps(scene, r.width_m, r.depth_m, r.ceiling_height_m),
          spec.fixtures,
        );
      const crew = new KitchenStaffCrew(rigs),
        cad = new KitchenCadFleet(),
        fleet = new CommissaryFleetController(manifest, "service");
      fleet.startServiceShift("human");
      const packet = fleet.snapshot();
      const p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb")),
        b = new KitchenMealService(stations, lab, "human", "soup-and-broccoli");
      const worker = "chef-line",
        a: MealAssignment = {
          id: "broccoli-finish",
          worker,
          station: "combi",
          phase: "collect",
          progress: 0,
        };
      b.assignments.set(worker, a);
      p.update(b);
      expect(p.broccoliFinish.plan(b, a)).toBeNull();
      steamBatch(b);
      p.update(b);
      // The dressed caddy has just been brought from the sink. Open the original leaf
      // under continuous collision detection before the finishing cook enters its sweep.
      for (let i = 0; i < 70; i++) {
        contacts.resolve(cad, packet, packet, [], () => {}, p.physical(b), new Map(), 1 / 30, ["combi_door"]);
      }
      const leaf = moving.doors.find((h) => h.door.name === "fx_combi_rollin_1_cavity_door")!;
      expect(leaf.angle, JSON.stringify(contacts.last!.agents.get(leaf.door.name)?.contacts[0]))
        .toBeCloseTo(3 * Math.PI / 4, 3);
      if (!rejection) {
        for (let i = 0; i < 140 && leaf.angle > .000001; i++) {
          contacts.resolve(cad, packet, packet, [], () => {}, p.physical(b), new Map(), 1 / 30, []);
        }
        expect(contacts.applianceHeat().steamOn).toBe(true);
        expect(leaf.angle).toBeCloseTo(0, 5);
        const bar = p.cargo.get("broccoli-stock")!.getObjectByName("handling-bar")!;
        const tip = new Box3().setFromObject(bar, true).min.x;
        const glass = new Raycaster(
          new Vector3(tip, bar.getWorldPosition(new Vector3()).y + .040, -stations.combi.work[1]),
          new Vector3(-1, 0, 0),
          0,
          .08,
        ).intersectObject(leaf.door, true)[0];
        expect(glass?.object.name).toContain("cavity_door");
        expect(glass!.distance).toBeGreaterThan(.020);
        for (let i = 0; i < 70; i++) {
          contacts.resolve(cad, packet, packet, [], () => {}, p.physical(b), new Map(), 1 / 30, [
            "combi_door",
          ]);
        }
        expect(contacts.applianceHeat().steamOn).toBe(false);
      }
      const stock = p.cargo.get("broccoli-stock")!, start = stock.getWorldPosition(new Vector3());
      const initial = b.side.drainableKg, dt = 1 / 30, yaw = stations.combi.yaw;
      if (rejection === "shelf") {
        contacts.world.addFixture("obstructed-steam-rail", [{
          shape: { kind: "box", c: [start.x, -start.z, start.y + 0.128], half: [0.10, 0.15, 0.004] },
        }]);
      }
      let key = "",
        seq = 0,
        stage = 0,
        stale = 0,
        prior = -1,
        debug = "",
        blocked = 0,
        caddyTicks = 0,
        closestTorsoM = Infinity,
        drip = false,
        sawDrop = false;
      for (let n = 0; n < 5700; n++) {
        const plan = p.broccoliFinish.plan(b, a, preset);
        if (!plan) break;
        if (rejection === "missing pan" && p.broccoliFinish.phase === "pour") stock.visible = false;
        const goal = { x: 0, y: 0, yaw }, target = plan.target.clone();
        for (let reach = 0.36; reach < 1.05; reach += 0.025) {
          goal.x = plan.stancePoint.x - reach * Math.cos(yaw);
          goal.y = -plan.stancePoint.z - reach * Math.sin(yaw);
          if (walk.clear([goal.x, goal.y], [goal.x, goal.y])) break;
        }
        if (stage < 2) {
          target.y += 0.14;
          if (!stage) {
            target.x = goal.x + 0.2 * Math.cos(yaw);
            target.z = -goal.y - 0.2 * Math.sin(yaw);
          }
        }
        const cmd = plan.key + "/" + stage;
        if (cmd !== key) {
          crew.dispatch({
            staff_id: worker,
            preset,
            seq: ++seq,
            ...(seq === 1 ? { at: { x: goal.x - .52, y: goal.y, yaw } } : {}),
            goal,
            activity: "prep",
            gesture: plan.gesture,
            carry_hand: "right",
            ...(stage === 2 ? { free_hand: "tuck" as const, walk_facing_rad: yaw } : {}),
            work_point: { x: target.x, y: -target.z, z: target.y },
          });
          key = cmd;
          stale = 0;
        }
        const motions = crew.propose(dt);
        contacts.resolve(
          cad,
          packet,
          packet,
          motions,
          () => {},
          p.physical(b, motions),
          new Map([[worker, plan.toolId]]),
          dt,
          ["combi_door"],
        );
        const accepted = contacts.last!.agents.get(worker)!;
        if (accepted.carried["side-dressing"]) {
          let gapM = Infinity;
          for (const link of ["torso_upper", "torso_lower"]) {
            for (const gap of contacts.world.gapsBetween({ agent: worker, link }, { agent: "side-dressing" }, 1.5)) {
              gapM = Math.min(gapM, gap.gap_m);
            }
          }
          expect(Number.isFinite(gapM)).toBe(true);
          closestTorsoM = Math.min(closestTorsoM, gapM);
          caddyTicks++;
        }
        for (const [id, pose] of Object.entries(accepted.carried)) p.accept(id, pose);
        if (accepted.contacts.some((c) => c.b.fixture === "obstructed-steam-rail")) blocked++;
        crew.commitFraction(worker, accepted.fraction);
        const f = crew.frames()[0]!,
          hand = f.sockets.pinch_grip_R,
          point = new Vector3(hand[0], hand[2], -hand[1]);
        if (stage < 2 && point.distanceTo(target) < 0.065) stage++;
        if (stage === 2) {
          const receipt = p.broccoliFinish.observe(
            b,
            a,
            f,
            dt,
            (...args) => contacts.supportsPlacement(...args),
          )!;
          expect(b.side.receiveFinish(receipt)).toBe(true);
          expect(b.side.massBalance().residualKg).toBeCloseTo(0, 9);
          drip ||= receipt.drainedKg > 0.03 && receipt.juiceIntoPanKg === 0;
          sawDrop ||= receipt.juiceAirborneKg > 0 && receipt.margarineAirborneKg > 0;
          if (receipt.complete) break;
        }
        const s = p.broccoliFinish.snapshot(),
          mass = s.drainedKg + s.juiceIntoPanKg + s.margarineIntoPanKg + s.juiceSpilledKg +
            s.margarineSpilledKg;
        if (Math.abs(prior - mass) > 1e-8) stale = 0;
        else stale++;
        prior = mass;
        debug = JSON.stringify({
          cmd,
          goal,
          hand: point.toArray(),
          target: target.toArray(),
          blocked: accepted.contacts[0],
          fraction: accepted.fraction,
          receipt: s,
        });
        if (stale > 240) break;
      }
      const s = p.broccoliFinish.snapshot();
      if (rejection === "shelf") {
        expect(blocked, debug).toBeGreaterThan(0);
        expect(s.drainedKg).toBe(0);
        expect(s.juiceInCupKg).toBeCloseTo(recipe.juiceKg, 12);
        expect(b.side.complete("broccoli-finish")).toBe(false);
        return;
      }
      expect(drip, debug).toBe(true);
      expect(s.drainedKg).toBeCloseTo(initial, 9);
      expect(sawDrop, debug).toBe(true);
      if (rejection === "missing pan") {
        expect(s.juiceSpilledKg, debug).toBeCloseTo(recipe.juiceKg, 8);
        expect(s.margarineSpilledKg).toBeCloseTo(recipe.margarineKg, 8);
        expect(s.juiceIntoPanKg + s.margarineIntoPanKg).toBe(0);
        expect(b.side.complete("broccoli-finish")).toBe(false);
        return;
      }
      expect(s.complete, debug).toBe(true);
      expect(caddyTicks).toBeGreaterThan(0);
      expect(closestTorsoM).toBeGreaterThanOrEqual(0);
      expect(s.rocks).toBe(4);
      expect(s.juiceIntoPanKg).toBeCloseTo(recipe.juiceKg, 9);
      expect(s.margarineIntoPanKg).toBeCloseTo(recipe.margarineKg, 9);
      expect(s.juiceSpilledKg + s.margarineSpilledKg + s.juiceAirborneKg + s.margarineAirborneKg).toBe(0);
      expect(b.side.complete("broccoli-finish")).toBe(true);
      expect(b.side.panKg).toBeCloseTo(recipe.cookedBroccoliKg + recipe.juiceKg + recipe.margarineKg, 9);
      expect(b.side.massBalance().residualKg).toBeCloseTo(0, 9);
      const serving = p.cargo.get("side-pan")!;
      Object.assign(b.lots["side-pan"], { at: "combi", kg: b.side.panKg });
      p.update(b);
      const originalGrip = stock.getObjectByName("meal_grip_cook")!.getWorldPosition(new Vector3());
      expect(
        serving.getObjectByName("meal_grip_cook")!.getWorldPosition(new Vector3()).distanceTo(originalGrip),
      )
        .toBeLessThan(1e-9);
      expect((stock.getObjectByName("hotel-pan") as Mesh).geometry).toBe(
        (serving.getObjectByName("hotel-pan") as Mesh).geometry,
      );
    },
    120_000,
  );
}

test("BroccoliFinish.observe ignores grabs and phase advances while the cook is still walking or turning", async () => {
  const b = new KitchenMealService(stations, lab, "human", "soup-and-broccoli");
  steamBatch(b);
  const p = await MealProps.load(stations, (id) => load("meal/" + id + ".glb"));
  p.update(b);
  const a: MealAssignment = {
    worker: "chef-line",
    id: "broccoli-finish",
    station: "combi",
    phase: "collect",
    progress: 0,
  };
  const plan = p.broccoliFinish.plan(b, a, "p50")!;
  expect(plan).not.toBeNull();
  expect(p.broccoliFinish.snapshot().phase).toBe("pan-grip");

  const pt = plan.target;
  const handKitchen: [number, number, number] = [pt.x, -pt.z, pt.y];
  const makeFrame = (phase: "walking" | "turning" | "approaching" | "working", timeS: number) => ({
    staff_id: "chef-line",
    preset: "p50" as const,
    time_s: timeS,
    phase,
    sockets: { pinch_grip_R: handKitchen },
  }) as unknown as Parameters<typeof p.broccoliFinish.observe>[2];

  for (const [i, phase] of (["walking", "turning", "approaching"] as const).entries()) {
    const r = p.broccoliFinish.observe(b, a, makeFrame(phase, (i + 1) / 30), 1 / 30)!;
    expect(r.phase).toBe("pan-grip");
  }

  const working = p.broccoliFinish.observe(b, a, makeFrame("working", 4 / 30), 1 / 30)!;
  expect(working.phase).toBe("lift");
});
