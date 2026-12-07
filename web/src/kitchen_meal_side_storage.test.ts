import { expect, test } from "bun:test";
import { Box3, Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { combiDeliveryRoute, combiDepartureRoute, combiPanApron, combiPanEntry } from "./kitchen/meal_combi";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";

const assets = new URL("../static/kitchen/", import.meta.url);
const read = (name: string) => Bun.file(new URL(name, assets));
const loader = new GLTFLoader();
const glb = async (name: string) => (await loader.parseAsync(await read(name).arrayBuffer(), "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const stations = mealStations(manifest.fixtures);
const staff = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, s: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", assets).href);
thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(thermal);

test("the loaded turn fits outside the speed racks and the straight section approaches the open oven from the south", async () => {
  const layout = manifestFromKitchenFiles(metadata, manifest),
    walls = layout.static_aabbs,
    walk = new KitchenWalkMap(layout.room_width_m, layout.room_depth_m, walls, .43, 1.85);
  const room = await glb("assets/commissary_catering_3200.glb"), moving = createKitchenMovers(room, manifest);
  const door = moving.doors.find((d) => d.door.name === "fx_combi_rollin_1_cavity_door")!;
  door.door.rotation.y -= 3 * Math.PI / 4;
  room.updateMatrixWorld(true);
  const radius = .8184, goal: [number, number] = [14.0826, 10.4955];
  const route = combiDeliveryRoute(
    walls,
    [5.17, 6.865],
    goal,
    radius,
    (a, b) => walk.route(a, b),
    door.door,
  )!;
  const boxes = (id: string) => walls.find((o) => o.id === id)!;
  const rack7 = boxes("speedrack-7"), rack8 = boxes("speedrack-8"), cart = boxes("carrier-sealed-2");
  const gate = route.findIndex((p, i) =>
    p[0] < rack7.min_m[0] && route[i + 1]![0] > rack8.max_m[0] && Math.abs(p[1] - route[i + 1]![1]) < 1e-7
  );
  expect(gate).toBeGreaterThanOrEqual(0);
  const [x, y] = route[gate]!;
  expect(x - cart.max_m[0]).toBeGreaterThan(radius);
  expect(rack7.min_m[0] - x).toBeGreaterThan(radius);
  expect(rack8.min_m[1] - y).toBeCloseTo(y - rack7.max_m[1], 8);
  expect(rack8.min_m[1] - rack7.max_m[1]).toBeLessThan(2 * radius);
  expect(route.at(-3)![1]).toBeLessThan(boxes("combi-rollin-1").min_m[1]);
  expect(route.at(-2)![1]).toBeLessThan(goal[1]);
  const cold = boxes("walkin-freezer-10x14");
  expect(route[0]![0] - cold.max_m[0]).toBeGreaterThan(1.067 + radius);
  expect(route[0]![1]).toBeGreaterThan((cold.min_m[1] + cold.max_m[1]) / 2);
  expect(route.at(-1)).toEqual(goal);
  const apron = combiPanApron(goal, stations.combi.yaw);
  const entry = combiPanEntry(goal, stations.combi.yaw);
  expect(apron[0] - boxes("holding-cab-1").max_m[0]).toBeGreaterThan(.30);
  expect(goal[1] - apron[1]).toBeCloseTo(.34, 6);
  expect(entry[1]).toBeCloseTo(goal[1], 6);
  expect(goal[0] - entry[0]).toBeCloseTo(.39, 6);
  const home: [number, number] = [3.88, 13.05];
  const depart = combiDepartureRoute(walls, [13.60, 10.45], home, (a, b) => walk.route(a, b))!;
  const clear = depart.find((p) => p[1] < boxes("combi-rollin-1").min_m[1])!;
  expect(clear[0] - boxes("holding-cab-1").max_m[0]).toBeGreaterThan(.34);
  expect(new Box3().setFromObject(door.door, true).min.x - clear[0]).toBeGreaterThan(.35);
  expect(depart.at(-1)).toEqual(home);
  expect(combiDepartureRoute(walls, home, [10, 8], (a, b) => walk.route(a, b))).toBeNull();
});

test(
  "the cooks take both cold loads, seat the broccoli behind the sealing oven door and wash the citrus",
  async () => {
    expect(await initKitchenWasm()).toBeTruthy();
    const b = new KitchenMealService(stations, lab, "human", "soup-and-broccoli", "storage");
    // Start the side at its cold stores. Exclude the unrelated main-course docket so both cooks
    // enter the side's genuine freezer and refrigerator jobs directly.
    const prepared = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
    for (const job of prepared.completed) b.completed.add(job);
    b.completed.add("serve");
    const room = await glb("assets/commissary_catering_3200.glb"), scene = new Scene();
    const spec = manifest.room_shell, moving = createKitchenMovers(room, manifest);
    const rich = addRichKitchenProps(scene, spec.width_m, spec.depth_m, spec.ceiling_height_m);
    const contacts = new ServiceContacts(room, moving, rich, manifest.fixtures),
      cadFleet = new KitchenCadFleet();
    scene.add(room, moving.rack, cadFleet.group);
    const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
    const props = await MealProps.load(stations, (id) => glb("meal/" + id + ".glb"));
    const cell = new MealWorkcell(
      { scene, controller, cadFleet, contacts, manifest },
      stations,
      staff,
      lab,
      props,
    );
    cell.start("human", "soup-and-broccoli", b);
    const caddy = props.cargo.get("side-lemons")!;
    const source = caddy.getWorldPosition(new Vector3()),
      g0 = props.cargoGripWorld("side-lemons", new Vector3(), "cook")!;
    const robotGrip = props.cargoGripWorld("side-lemons", new Vector3(), "humanoid")!;
    expect(g0.y - robotGrip.y).toBeCloseTo(.133, 6);
    const idle = {
      source: "idle",
      frame_seq: 0,
      latency_ms: 0,
      collision_risk: 0,
      steering_rad: 0,
      accel_mps2: 0,
      speed_mps: 0,
    };
    const dt = 1 / 30;
    let packet = controller.snapshot(), held = 0, furthest = 0, open = false, owner = "";
    let frozenHeld = 0, frozenOpen = false, ovenAisle = false, panCarryM = 0, sealedWithStock = false;
    const freezerPan = props.cargo.get("broccoli-stock")!;
    const panSource = freezerPan.getWorldPosition(new Vector3()), panPosition = new Vector3();
    for (let t = 0; t < 180 / dt && !(sealedWithStock && b.completed.has("lemon-wash")); t++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      if (t % 30 === 0) cell.advanceCooking();
      sealedWithStock ||= b.completed.has("broccoli-stock") && contacts.applianceHeat().steamOn &&
        b.side.steamHeatJ > 0;
      const holder = b.lots["side-lemons"].holder;
      if (holder) {
        if (held === 0) {
          const load = props.loadFor(b, holder)!;
          expect(load.kg).toBeCloseTo(b.lots["side-lemons"].kg + .28, 8);
          expect(load.size_m![0]).toBeCloseTo(.25, 5);
          expect(load.size_m![2]).toBeCloseTo(.167, 5);
        }
        owner = holder;
        held++;
        furthest = Math.max(furthest, source.distanceTo(caddy.getWorldPosition(new Vector3())));
        open ||= contacts.canCollect("cooler", caddy);
      }
      if (b.lots["broccoli-stock"].holder) {
        if (frozenHeld === 0) {
          const load = props.loadFor(b, b.lots["broccoli-stock"].holder)!;
          expect(load.kg).toBeCloseTo(b.lots["broccoli-stock"].kg + .82, 8);
          expect(load.size_m![0]).toBeCloseTo(.508, 4);
          expect(load.size_m![1]).toBeGreaterThan(.3048);
          expect(load.size_m![2]).toBeCloseTo(.157, 4);
        }
        frozenHeld++;
        frozenOpen ||= contacts.canCollect("freezer", freezerPan);
        freezerPan.getWorldPosition(panPosition);
        panCarryM = Math.max(panCarryM, panPosition.distanceTo(panSource));
        ovenAisle ||= panPosition.x > 13.40 && -panPosition.z > 9.20;
      }
    }
    const last = cell.snapshot()!;
    const diagnostic = JSON.stringify({
      assignments: last.assignments,
      history: last.history,
      contacts: last.contacts.slice(0, 3),
      held,
      owner,
      furthest,
      frozenHeld,
      frozenOpen,
      ovenAisle,
      panCarryM,
      sealedWithStock,
      side: b.side.stage,
    });
    expect(held, diagnostic).toBeGreaterThan(10);
    expect(open).toBe(true);
    expect(furthest, diagnostic).toBeGreaterThan(14);
    expect(b.completed.has("lemon-wash"), diagnostic).toBe(true);
    expect(b.lots["side-lemons"].holder).toBeNull();
    expect(b.side.rindKg).toBeGreaterThan(0);
    expect(frozenHeld, diagnostic).toBeGreaterThan(10);
    expect(frozenOpen, diagnostic).toBe(true);
    expect(panCarryM, diagnostic).toBeGreaterThan(8.5);
    expect(ovenAisle, diagnostic).toBe(true);
    expect(sealedWithStock, diagnostic).toBe(true);
  },
  120_000,
);
