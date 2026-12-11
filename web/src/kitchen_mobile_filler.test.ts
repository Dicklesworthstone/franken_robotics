import { expect, test } from "bun:test";
import { Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { BUILTIN_COMMISSARY, CommissaryFleetController, manifestFromKitchenFiles, type KitchenAabb } from "./kitchen/lie_fleet";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { MOBILE_ARM_REST } from "./figures/mobile-arm";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, minestroneIngredients } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import type { SolidShape } from "./kitchen/spatial_contacts";

const assets = new URL("../static/kitchen/", import.meta.url);
const file = (path: string) => Bun.file(new URL(path, assets));
const loader = new GLTFLoader();
const glb = async (path: string) => (await loader.parseAsync(await file(path).arrayBuffer(), "")).scene;
async function commissionedKitchen() {
  const room = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
  const metadata = await file("assets/commissary_catering_3200.site_metadata.json").json();
  const model = await glb("assets/commissary_catering_3200.glb");
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", assets).href);
  installEquipmentContacts(model, room, await glb("fixtures/equipment_contacts.glb"));
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", assets).href);
  const scene = new Scene(), shell = room.room_shell;
  const contacts = new ServiceContacts(
    model,
    createKitchenMovers(model, room),
    addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m),
    room.fixtures,
  );
  return { contacts, room, scene, manifest: manifestFromKitchenFiles(metadata, room) };
}

const dt = 1 / 30,
  idle = {
    source: "idle",
    frame_seq: 0,
    latency_ms: 0,
    speed_mps: 0,
    collision_risk: 0,
    steering_rad: 0,
    accel_mps2: 0,
  };

test("the low steel barrier arrests the measured chassis and the unguarded controller keeps its full arm envelope", async () => {
  const wasm = await initKitchenWasm();
  if (!wasm) throw Error("Native kitchen dynamics are required");
  const spec = ARCHETYPE_CATALOG["mobile-manipulator"]!, wall = 8;
  const barrier = {
    id: "low-steel",
    min_m: [wall, 5, 0] as [number, number, number],
    max_m: [wall + .04, 11, .16] as [number, number, number],
  };
  for (const detailed of [false, true]) {
    const controller = new CommissaryFleetController({
      ...BUILTIN_COMMISSARY,
      static_aabbs: [barrier],
      service_static_aabbs: [barrier],
    }, "service");
    const id = controller.addRobot("mobile-manipulator", "wheel-test", { position: [6, 8, 0], yaw: 0 });
    for (const r of [...controller.robots]) if (r.id !== id) controller.removeRobot(r.id);
    controller.setWorkArmCommand(id, { angles: [...MOBILE_ARM_REST], opening: 1 });
    const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
    contacts.world.addFixture(barrier.id, [{ shape: { kind: "box", c: [wall + .02, 8, .08], half: [.02, 3, .08] } }]);
    controller.setMotionAcceptance((a, b) => contacts.patrol(cad, a, b), {
      coldRoomDoors: false,
      articulatedRobots: detailed,
    });
    controller.setTaskPath(id, [[wall + 1, 8, 0]], "approach steel barrier", { yaw: 0, toleranceM: .008 });
    let furthest = 6, force = 0;
    for (let i = 0; i < 30 * 12; i++) {
      const r = controller.step(dt, idle).robots[0]!;
      furthest = Math.max(furthest, r.pose_blender_m.x);
      force = Math.max(force, r.mechanics.contact.bumper_force_n);
    }
    const half = detailed ? Math.max(spec.chassisHull!.halfLen, .48 * spec.wheelbase_m) : spec.hull_half_len_m;
    expect(furthest + half).toBeLessThanOrEqual(wall + .003);
    if (detailed) expect(furthest).toBeGreaterThan(wall - spec.hull_half_len_m + .15);
    else expect(force).toBeGreaterThan(10);

    // Bring the same native bumper to within one substep of the steel with
    // forward momentum. The driver's earlier braking cannot mask a missed impact.
    const native = new wasm.WasmKitchenPhysics();
    try {
      native.set_obstacles(Float64Array.of(1, wall, 5, wall + .04, 11, .7));
      native.set_contact_heights(
        Float64Array.of(detailed ? spec.chassisHull!.height : spec.height_m),
        Float64Array.of(0),
      );
      const body = Float64Array.of(
        1,
        wall - half - .001,
        8,
        0,
        .8,
        0,
        0,
        half,
        spec.hull_half_wid_m,
        spec.mass_kg,
        spec.inertia_zz_kgm2,
        spec.wheelbase_m,
        spec.track_width_m,
        spec.com_height_m,
        wall + 1,
        8,
        0,
        .8,
        0,
        0,
        0,
      );
      const step = () => native.step_fleet(16, 20, 1 / 120, false, body);
      const before = step();
      expect(before[20]).toBe(0);
      body.set(before.subarray(0, 6), 1);
      const hit = step();
      expect(hit[21]).toBeGreaterThan(10);
      expect(hit[22]).toBe(1);
      expect(hit[23]).toBeCloseTo(wall, 5);
    } finally {
      native.free?.();
    }
  }
});

test("the guarded mobile patrol uses the prep aisle and still stops its arm at elevated steel", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const id = "mobile-manip-01";
  for (const blocked of [false, true]) {
    const { contacts, manifest } = await commissionedKitchen();
    const steel: KitchenAabb = { id: "overhead steel", min_m: [5.58, 12.71, .83], max_m: [5.62, 13.49, 1.05] };
    if (blocked) {
      manifest.static_aabbs.push(steel);
      contacts.world.addFixture(steel.id, [
        { shape: { kind: "box", c: [5.60, 13.10, .94], half: [.02, .39, .11] } },
      ]);
    }
    const fleet = new CommissaryFleetController(manifest, "patrol"), cad = new KitchenCadFleet();
    fleet.setMotionAcceptance((before, proposed) => contacts.patrol(cad, before, proposed), {
      coldRoomDoors: false, articulatedRobots: true,
    });
    const onStart = fleet.snapshot().robots.find(r => r.id === id)!;
    const tableSouth = manifest.static_aabbs.find(b => b.id === "preptable-prep-2")!;
    const tableNorth = manifest.static_aabbs.find(b => b.id === "preptable-prep-4")!;
    const spec = ARCHETYPE_CATALOG["mobile-manipulator"]!;
    const halfWidth = Math.max(spec.chassisHull!.halfWid, spec.track_width_m * .52);
    const expectedGap = Math.min(onStart.pose_blender_m.y - tableSouth.max_m[1], tableNorth.min_m[1] - onStart.pose_blender_m.y)
      - halfWidth;
    expect(fleet.patrolCameraClearance(id)).toBeCloseTo(expectedGap, 9);
    expect(onStart.wm_fusion.min_clearance_m).toBeCloseTo(expectedGap, 9);

    let first = onStart.pose_blender_m, nativeBumper = 0, armContact = 0;
    const visited = new Set<string>();
    for (let tick = 1; tick <= (blocked ? 200 : 1800); tick++) {
      const packet = fleet.step(dt, idle);
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      const body = packet.robots.find(r => r.id === id)!;
      if (body.goal_waypoint !== onStart.goal_waypoint) visited.add(body.goal_waypoint);
      if (tick === 17) first = body.pose_blender_m;
      if (!blocked && tick === 57) {
        expect(Math.hypot(body.pose_blender_m.x - first.x, body.pose_blender_m.y - first.y)).toBeGreaterThan(.15);
      }
      const receipt = contacts.last?.agents.get(id);
      if (receipt && receipt.fraction < 1 && receipt.contacts.some(pair => pair.b.fixture === steel.id && /^arm[1-7]$|^gripper$|^jaw\./.test(pair.a.link ?? ""))) {
        armContact++;
      }
      nativeBumper = Math.max(nativeBumper, body.mechanics.contact.bumper_force_n);
    }
    if (blocked) {
      expect(armContact).toBeGreaterThan(20);
      expect(nativeBumper).toBe(0);
      expect(visited.size).toBe(0);
      const stopped = fleet.snapshot().robots.find(r => r.id === id)!;
      expect(stopped.pose_blender_m.x + spec.chassisHull!.halfLen).toBeLessThan(steel.min_m[0] - .1);
    } else {
      expect(visited).toEqual(new Set(["dish_pit_return", "spine_mid_junction"]));
      expect(fleet.snapshot().robots.find(r => r.id === id)?.goal_waypoint).toBe(onStart.goal_waypoint);
    }
  }
}, 90_000);

for (const obstruction of ["clear", "steel cover", "wheel stop"] as const) {
  test(`the dispatched mobile pasta filler with ${obstruction}`, async () => {
    expect(await initKitchenWasm()).toBeTruthy();
    thermal.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
    const { contacts, room, scene, manifest } = await commissionedKitchen();
    const stations = mealStations(room.fixtures), cadFleet = new KitchenCadFleet();
    const props = await MealProps.load(stations, (id) => glb("meal/" + id + ".glb"));
    const controller = new CommissaryFleetController(manifest, "service");
    const range = await import(new URL("twin/frob_kitchen_twin.js", assets).href);
    range.initSync({ module: await file("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
    const cold = await import(new URL("twin/frob_kitchen_cold.js", assets).href);
    cold.initSync({ module: await file("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
    const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), range), cold);
    const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
    const batch = new KitchenMealService(stations, lab, "one-cook-mobile", "minestrone", "storage");
    const cell = new MealWorkcell(
      { scene, controller, cadFleet, contacts, manifest: room },
      stations,
      rigs,
      lab,
      props,
    );
    cell.start("one-cook-mobile", "minestrone", batch);
    const id = "mobile-manip-01";
    const cap = props.root.getObjectByName("pasta-filler")!.getObjectByName("control_touch")!.getWorldPosition(
      new Vector3(),
    );
    const guard: SolidShape = obstruction === "wheel stop"
      ? { kind: "box", c: [cap.x - .61, -cap.z + .10, .14], half: [.012, .30, .13] }
      : { kind: "box", c: [cap.x - .022, -cap.z, cap.y], half: [.002, .07, .055] };
    if (obstruction !== "clear") contacts.world.addFixture(obstruction, [{ shape: guard }]);
    let packet = controller.snapshot(), assigned = false, hitLink: string | undefined;
    let worked = 0, misses = 0, mostCompressed = 0;
    for (let i = 0; i < 30 * 95; i++) {
      const touch = props.pastaFiller.robotTouch(id, cadFleet, contacts.grasp.pastaPalmContact(id));
      const drawn = props.pastaFiller.snapshot().drawnKg;
      cell.beforeStep(dt, packet);
      const read = props.pastaFiller.snapshot();
      if (read.drawnKg > drawn) {
        expect(touch?.a.link).toBe("jaw.left.finger");
        expect(touch!.gap_m).toBeLessThan(0);
        mostCompressed = Math.min(mostCompressed, touch!.gap_m);
        worked++;
      } else if (!touch) misses++;
      assigned ||= batch.assignments.get(id)?.id === "water";
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      const hit = contacts.last?.agents.get(id)?.contacts.find((c) => c.b.fixture === obstruction);
      if (hit?.a.link) hitLink = hit.a.link;
      if (batch.completed.has("water") || hitLink && i > 30 * 30) break;
    }
    expect(assigned).toBe(true);
    expect(misses).toBeGreaterThan(30);
    const end = props.pastaFiller.snapshot();
    if (obstruction === "clear") {
      expect(batch.history).toContainEqual(expect.objectContaining({ id: "water", worker: id }));
      expect(worked).toBeGreaterThan(1000);
      expect(mostCompressed).toBeGreaterThanOrEqual(-.001001);
      expect(end.receivedKg).toBeCloseTo(minestroneIngredients.pastaWaterKg, 9);
      expect(end.drawnKg).toBeCloseTo(end.receivedKg, 9);
      expect(end.airborneKg + end.spilledKg + end.valveTravelM + end.flowKgS).toBe(0);
      expect(contacts.world.gapsBetween({ agent: id }, { agent: "pasta-filler" }, .015)).toHaveLength(0);
    } else {
      expect(hitLink).toBeDefined();
      expect(hitLink).toMatch(obstruction === "wheel stop" ? /base|wheel|caster/ : /jaw\.|gripper/);
      expect(worked).toBe(0);
      expect(end.drawnKg + end.receivedKg + end.peakValveTravelM).toBe(0);
      expect(batch.completed.has("water")).toBe(false);
    }
    cell.stop();
  }, 120000);
}
