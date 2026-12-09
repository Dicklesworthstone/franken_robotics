import { expect, test } from "bun:test";
import { Box3, InstancedMesh, LatheGeometry, Mesh, Quaternion, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { servingShelf } from "./kitchen/meal_side";
import { broccoliPourPoint } from "./kitchen/meal_side_props";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url);
const read = (path: string) => Bun.file(new URL(path, dir));
const loader = new GLTFLoader();
const model = async (path: string) => (await loader.parseAsync(await read(path).arrayBuffer(), "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const stations = mealStations(manifest.fixtures);
const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const twin = await import(new URL("twin/frob_kitchen_twin.js", dir).href);
twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href);
cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (model: import("three").Group, manifest: unknown) => MovingFixtures;
  addRichKitchenProps: (scene: Scene, width: number, depth: number, ceiling: number) => import("three").Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

type Part = "soup" | "pasta" | "broccoli";

/** The public serving-counter opening supplies already-cooked inventory. All three pans and
 * both sets of bowls stay in the same room through the two consecutive service jobs. */
test(
  "the original commissary serves 75 real pours from cooked inventory and reseats its ladle",
  async () => {
    expect(await initKitchenWasm()).toBeTruthy();
    const batch = new KitchenMealService(stations, lab, "human", "soup-and-broccoli", "pass");
    const full = await model("assets/commissary_catering_3200.glb");
    const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
    installEquipmentContacts(full, manifest, await model("fixtures/equipment_contacts.glb"));
    const movers = createKitchenMovers(full, manifest), scene = new Scene();
    const room = manifest.room_shell;
    const equipment = addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m);
    const contacts = new ServiceContacts(full, movers, equipment, manifest.fixtures),
      cadFleet = new KitchenCadFleet();
    scene.add(full, movers.rack, cadFleet.group);
    const controller = new CommissaryFleetController(
      manifestFromKitchenFiles(metadata, manifest),
      "service",
    );
    const props = await MealProps.load(stations, (id) => model("meal/" + id + ".glb"));
    const cell = new MealWorkcell(
      { scene, contacts, controller, cadFleet, manifest },
      stations,
      rigs,
      lab,
      props,
    );
    cell.start("human", "soup-and-broccoli", batch);
    const components: Part[] = ["soup", "pasta", "broccoli"];
    const source = new Map(
      components.map((c) => [c, c === "broccoli" ? batch.side.panKg : batch[c].contentsKg]),
    );
    const carried = new Set<string>(), poured = new Set<string>();
    let ladledFlorets = 0, previousServingWork = 0, largestServingWorkLoss = 0;
    let lastSoupKg = 0;
    let holdingHotel = false;
    let emptyHotelSeat: { position: Vector3; rotation: Quaternion } | undefined;
    const airbornePasta = new Set<number>();
    // All three stocked vessels are solid before either cook starts. Measure their
    // complete fitted steel envelopes in the original serving-counter arrangement.
    const hotels = (["soup-pan", "pasta-pan", "side-pan"] as const).map(id =>
      new Box3().setFromObject(props.cargo.get(id)!, true));
    for (let i = 1; i < hotels.length; i++) {
      expect(hotels[i]!.min.x - hotels[i - 1]!.max.x).toBeGreaterThan(0.002);
    }
    const rack = props.physical(batch).find((p) => p.id === "service-ladle")!.mesh;
    const park = rack.getWorldPosition(new Vector3()), parkQ = rack.getWorldQuaternion(new Quaternion());
    const energy = () => batch.soup.passHeatJ + batch.pasta.passHeatJ + batch.side.passHeatJ;
    const energyStart = energy();
    let peakFoodW = 0, priorHeatJ = energyStart;
    const dt = 1 / 30,
      output = {
        source: "idle",
        frame_seq: 0,
        latency_ms: 0,
        collision_risk: 0,
        steering_rad: 0,
        accel_mps2: 0,
        speed_mps: 0,
      };
    let packet = controller.snapshot();
    for (let t = 0; t < 900 / dt && !batch.finished; t++) {
      const before = components.map((c) => batch.portionsServed(c));
      const dishes = components.map((c, i) => {
        const id = (c === "broccoli" ? "broccoli-bowl-" : "service-bowl-") +
          (1 + Math.min(4, Math.floor(before[i]! / 5)));
        return props.physical(batch).find((p) => p.id === id)!.mesh;
      });
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, output);
      cell.afterStep(packet);
      cell.syncVisuals();
      const serving = [...batch.assignments.values()].find(a => a.id === "serve");
      if (serving) {
        largestServingWorkLoss = Math.max(largestServingWorkLoss, previousServingWork - serving.progress);
        previousServingWork = serving.progress;
      }
      const heatJ = energy();
      peakFoodW = Math.max(peakFoodW, (heatJ - priorHeatJ) / dt);
      priorHeatJ = heatJ;
      const ladle = props.physical(batch).find((p) => p.id === "service-ladle")!;
      const rim = ladle.mesh.getObjectByName("pour_target")!;
      const filling = props.tools.portion();
      const pan = props.tools.pan;
      if (holdingHotel && !pan?.held) {
        const hotel = props.cargo.get("soup-pan")!;
        const steel = hotel.getObjectByName("asset_nsf_hotel_pan_half_4in") as Mesh;
        const vertices = steel.geometry.getAttribute("position");
        steel.geometry.computeBoundingBox();
        const bottom = steel.geometry.boundingBox!.min.y;
        const heights = new Set<number>();
        for (let i = 0; i < vertices.count; i++) {
          if (vertices.getY(i) === bottom) {
            heights.add(steel.localToWorld(new Vector3().fromBufferAttribute(vertices, i)).y);
          }
        }
        expect(heights.size).toBeGreaterThan(0);
        for (const y of heights) expect(Math.abs(y - stations.pass.work[2])).toBeLessThan(0.002);
        expect(contacts.supportsPlacement("soup-pan", "chef-prep", stations.pass.fixture)).toBe(true);
        emptyHotelSeat = { position: hotel.getWorldPosition(new Vector3()), rotation: hotel.getWorldQuaternion(new Quaternion()) };
      }
      holdingHotel = Boolean(pan?.held);
      const pasta = batch.pastaAtPass;
      if (pasta && pasta.airborneKg > 0) airbornePasta.add(pasta.ordinal);
      if (pan?.held && batch.portionsServed("soup") < 25) {
        const key = "soup/" + batch.portionsServed("soup");
        const carriedPan = contacts.last!.agents.get("chef-prep")!.carried["soup-pan"];
        if (carriedPan) carried.add(key);
      }
      if (filling && (filling.component !== "soup" || props.tools.soup.heldKg > 1e-6)) {
        const key = filling.component + "/" + filling.ordinal;
        if (!carried.has(key)) {
          const food = filling.component === "soup"
            ? props.tools.soup.root.getObjectByName("measured soup in serving ladle")
            : rim.children.find((child) => child.name.startsWith("spoonful-"));
          expect(food).toBeDefined();
          expect(food!.visible).toBe(true);
          if (filling.component === "broccoli") {
            const remaining = 25 - filling.ordinal,
              florets = Math.round(105 * remaining / 25) - Math.round(105 * (remaining - 1) / 25);
            expect(food!.name).toBe("spoonful-broccoli-" + florets);
            expect(props.physical(batch).find((p) => p.id === "side-pan")!.mesh.userData.portions).toBe(
              remaining - 1,
            );
            ladledFlorets += florets;
          } else {
            if (filling.component === "pasta") {
              expect(food).toBeInstanceOf(InstancedMesh);
              expect((food as InstancedMesh).geometry).toBe(props.pastaDrain.cookedElbows.geometry);
              expect((food as InstancedMesh).count).toBeGreaterThan(0);
              expect(batch.pastaInLadle.contentsKg).toBeGreaterThan(0);
            }
            if (filling.component === "soup") {
              const normal = new Vector3(0, 1, 0).transformDirection(ladle.mesh.matrixWorld);
              const from = food!.getWorldPosition(new Vector3()).addScaledVector(normal, 0.12);
              ladle.mesh.updateMatrixWorld(true);
              const hits = new Raycaster(from, normal.negate()).intersectObjects([ladle.mesh, food!], true);
              expect(hits[0]?.object.name).toBe(food!.name);
            }
          }
          expect(ladle.holder).toBe("chef-prep");
          expect(contacts.last!.agents.get("chef-prep")!.carried["service-ladle"]).toBeDefined();
          carried.add(key);
        }
      }
      components.forEach((c, i) => {
        const prior = before[i]!, next = batch.portionsServed(c);
        if (next === prior) return;
        expect(next).toBe(prior + 1);
        const key = c + "/" + prior;
        expect(carried.has(key)).toBe(true);
        expect(poured.has(key)).toBe(false);
        const dish = dishes[i]!;
        if (c === "soup") {
          // Soup is credited on arrival. The cook can finish the shallow heel by tipping
          // the original hotel, and the ladle can already be moving when a drop lands.
          const shell = dish.children.find((n): n is Mesh<LatheGeometry> =>
            n instanceof Mesh && n.geometry instanceof LatheGeometry && !n.userData.liquid)!;
          const hit = shell.worldToLocal(props.tools.soup.lastLanding!.clone());
          const profile = shell.geometry.parameters.points;
          const height = Math.max(...profile.map(p => p.y));
          const radius = Math.min(...profile.filter(p => p.y === height).map(p => p.x));
          expect(hit.y).toBeCloseTo(height, 6);
          expect(Math.hypot(hit.x, hit.z)).toBeLessThan(radius);
          expect(batch.soupAtPass.landedKg).toBeGreaterThan(lastSoupKg);
          lastSoupKg = batch.soupAtPass.landedKg;
          expect(batch.familySoup[Math.floor(prior / 5)]!.contentsKg)
            .toBeGreaterThanOrEqual((1 + prior % 5) * batch.soupAtPass.kgPerGuest - 1e-8);
          expect(batch.soupAtPass.spilledKg).toBe(0);
        } else if (c === "pasta") {
          const landed = props.tools.pasta.lastLanding!;
          const shell = dish.children.find((n): n is Mesh<LatheGeometry> =>
            n instanceof Mesh && n.geometry instanceof LatheGeometry && !n.userData.liquid)!;
          const at = shell.worldToLocal(landed.world.clone());
          const profile = shell.geometry.parameters.points, lip = Math.max(...profile.map(p => p.y));
          const radius = Math.min(...profile.filter(p => p.y === lip).map(p => p.x));
          expect(landed.bowl).toBe(Math.floor(prior / 5));
          expect(airbornePasta.has(prior)).toBe(true);
          expect(Math.hypot(at.x, at.z)).toBeLessThan(radius);
          expect(at.y).toBeGreaterThan(0);
          const elbow = props.pastaDrain.cookedElbows.geometry;
          elbow.computeBoundingSphere();
          expect(at.y).toBeLessThan(lip + 2 * elbow.boundingSphere!.radius);
          expect(pasta!.airborneKg + pasta!.heldKg + pasta!.spilledKg).toBeLessThan(1e-8);
          expect(pasta!.settledKgByBowl[landed.bowl]!).toBeCloseTo((1 + prior % 5) * source.get("pasta")! / 25, 8);
        } else {
          const target = broccoliPourPoint(dish);
          expect(rim.getWorldPosition(new Vector3()).distanceTo(target)).toBeLessThan(0.035);
          expect(new Vector3(0, 1, 0).transformDirection(ladle.mesh.matrixWorld).y).toBeLessThan(0.59);
        }
        const receivedC = c === "soup" ? batch.familySoup[Math.floor(prior / 5)]!.temperatureC :
          c === "pasta" ? batch.familyPasta[Math.floor(prior / 5)]!.temperatureC : batch.side.temperatureC;
        expect(receivedC).toBeGreaterThanOrEqual(c === "broccoli" ? (135 - 32) * 5 / 9 : 60);
        poured.add(key);
      });
    }
    const actual = cell.snapshot()!;
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    expect(actual.contactStats!.staticSolids).toBeGreaterThan(1000);
    expect(batch.finished, JSON.stringify(actual.assignments)).toBe(true);
    expect(batch.history.map((h) => h.id)).toEqual(["serve", "broccoli-serve"]);
    expect(emptyHotelSeat).toBeDefined();
    const parkedHotel = props.cargo.get("soup-pan")!;
    expect(parkedHotel.getWorldPosition(new Vector3()).distanceTo(emptyHotelSeat!.position)).toBeLessThan(1e-8);
    expect(parkedHotel.getWorldQuaternion(new Quaternion()).angleTo(emptyHotelSeat!.rotation)).toBeLessThan(1e-6);
    expect(carried.size).toBe(25 * components.length);
    expect(poured.size).toBe(25 * components.length);
    expect(ladledFlorets).toBe(105);
    expect(largestServingWorkLoss).toBeLessThan(1e-8);
    expect(props.physical(batch).find((p) => p.id === "service-ladle")!.holder).toBeNull();
    expect(rack.getWorldPosition(new Vector3()).distanceTo(park)).toBeLessThan(0.006);
    expect(rack.getWorldQuaternion(new Quaternion()).angleTo(parkQ)).toBeLessThan(0.04);
    expect(peakFoodW).toBeLessThanOrEqual(servingShelf.ratedW * servingShelf.transferEfficiency + 1e-6);
    const bowls = batch.dishes.map((d, i) => ({
      soup: d.soupKg,
      pasta: d.pastaKg,
      broccoli: batch.side.dishes[i]!.kg,
    }));
    expect(bowls).toHaveLength(5);
    for (const bowl of bowls) {
      for (const [c, kg] of Object.entries(bowl)) {
        expect(kg).toBeCloseTo(source.get(c as Part)! / 5, 7);
      }
    }
    console.info(
      JSON.stringify({
        source: "cooked inventory",
        elapsedS: batch.elapsedS,
        portions: poured.size,
        shelfHeatWh: (energy() - energyStart) / 3600,
        peakFoodW,
        bowlsKg: bowls,
      }),
    );
  },
  420_000,
);
