import { expect, test } from "bun:test";
import { Box3, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { flatHotelSeat, ServingPan } from "./kitchen/serving_pan";
import { servingOrientation } from "./kitchen/serving_ladle";
import type { RigidPose, SolidShape } from "./kitchen/spatial_contacts";
import * as wasm from "../static/kitchen/thermal/fs_kitchen_engine.js";

const assets = new URL("../static/kitchen/", import.meta.url);
const file = (p: string) => Bun.file(new URL(p, assets));
const manifest = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
const stations = mealStations(manifest.fixtures);
wasm.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(wasm);
const load = () => MealProps.load(stations, async id => (await new GLTFLoader().parseAsync(
  await file("meal/" + id + ".glb").arrayBuffer(), "")).scene);

test("the metered ladle clears the actual steel floor at either inclination of a hand-delivered hotel", async () => {
  const props = await load(), batch = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
  props.update(batch);
  const hotel = props.cargo.get("soup-pan")!, ladle = props.physical(batch).find(p => p.id === "service-ladle")!.mesh;
  const socket = ladle.getObjectByName("pour_target")!, steel = ladle.userData.contactShapes as SolidShape[];
  for (const inclination of [0, 0.037, -0.09]) {
    hotel.quaternion.setFromAxisAngle(new Vector3(0.57, 0, 0.82).normalize(), inclination);
    const site = hotel.localToWorld(new Vector3(0.045, 0.032, -0.018));
    for (const roll of [0.12, 0.70, 1.18]) {
      const rotation = servingOrientation(1.57, 0.54, roll);
      const command = props.tools.soup.scoopRim(site, rotation);
      ladle.quaternion.copy(rotation);
      ladle.position.add(command.clone().sub(socket.getWorldPosition(new Vector3())));
      let least = Infinity;
      for (const shape of steel) if (shape.kind === "hull") {
        for (const [x, y, z] of shape.points) {
          const local = hotel.worldToLocal(ladle.localToWorld(new Vector3(x, z, -y)));
          least = Math.min(least, local.y - 0.003);
        }
      }
      expect(least).toBeCloseTo(0.002, 5);
    }
  }
});

test("the empty soup hotel's whole footprint lands on the flat steel at the aisle-side delivery tolerance", async () => {
  const props = await load();
  props.update(new KitchenMealService(stations, lab, "human", "minestrone", "pass"));
  const steel = props.cargo.get("soup-pan")!.getObjectByName("asset_nsf_hotel_pan_half_4in")!;
  const footprint = new Box3().setFromObject(steel, true);
  const scene = (await new GLTFLoader().parseAsync(await file("assets/commissary_catering_3200.glb").arrayBuffer(), "")).scene;
  const fitted = (await new GLTFLoader().parseAsync(await file("fixtures/equipment_contacts.glb").arrayBuffer(), "")).scene;
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", assets).href);
  installEquipmentContacts(scene, manifest, fitted);
  scene.updateMatrixWorld(true);
  const table = scene.getObjectByName("fx_" + stations.pass.fixture.replaceAll("-", "_"))!;
  const ray = new Raycaster(), down = new Vector3(0, -1, 0);
  ray.layers.mask = table.layers.mask;
  const towardAisle = new Vector3(-Math.cos(stations.pass.yaw), 0, Math.sin(stations.pass.yaw));
  const height = stations.pass.work[2];
  const original = props.cargo.get("soup-pan")!.getWorldPosition(new Vector3());
  const steelBox = footprint.clone().translate(original.clone().negate());
  const flat = flatHotelSeat(original, new Quaternion(), steelBox, stations.pass, table);
  expect(flat).toBeDefined();
  const offset = flat!.sub(original);
  expect(offset.dot(towardAisle)).toBeLessThan(0);
  let raisedEdge = 0;
  for (const x of [footprint.min.x, footprint.max.x]) for (const z of [footprint.min.z, footprint.max.z]) {
    const from = new Vector3(x, height + .10, z).addScaledVector(towardAisle, .008);
    ray.set(from, down);
    raisedEdge = Math.max(raisedEdge, ray.intersectObject(table, false)[0]!.point.y - height);
    ray.set(from.add(offset), down);
    const hit = ray.intersectObject(table, false)[0]!;
    expect(hit).toBeDefined();
    expect(hit.point.y).toBeCloseTo(height, 5);
    expect(hit.face!.normal.clone().transformDirection(hit.object.matrixWorld).y).toBeGreaterThan(.99999);
  }
  expect(raisedEdge).toBeGreaterThan(.010);
  const overAisle = original.clone().addScaledVector(towardAisle, .60);
  expect(flatHotelSeat(overAisle, new Quaternion(), steelBox, stations.pass, table)).toBeUndefined();
});

test("the visible broth has a horizontal, mass-dependent surface inside a tipped hotel", async () => {
  const p = await load(), pan = p.cargo.get("soup-pan")!, flow = new ServingPan(pan);
  pan.quaternion.setFromAxisAngle(new Vector3(1, 0, -1).normalize(), 1.22);
  pan.updateMatrixWorld(true);
  const height = (kg: number) => {
    expect(flow.paint(kg)).toBe(true);
    const surface = pan.getObjectByName("free surface in the tipped soup hotel") as Mesh;
    const xyz = surface.geometry.getAttribute("position"), count = surface.geometry.drawRange.count;
    expect(count).toBeGreaterThanOrEqual(9);
    const y = Array.from({ length: count }, (_, i) => surface.localToWorld(new Vector3().fromBufferAttribute(xyz, i)).y);
    expect(Math.max(...y) - Math.min(...y)).toBeLessThan(4e-8);
    return y[0]!;
  };
  expect(height(0.7)).toBeGreaterThan(height(0.3));
  expect(flow.paint(0)).toBe(false);
  expect(pan.getObjectByName("free surface in the tipped soup hotel")!.visible).toBe(false);
  pan.quaternion.identity(); pan.updateMatrixWorld(true);
  expect(flow.paint(0.7)).toBe(false);
});

test("a carried hotel loses the mixed food, water and sensible heat crossing its lowest steel flange", async () => {
  const p = await load(), b = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
  const lot = b.lots["soup-pan"], hotel = b.soupHotel, dt = 1 / 30;
  lot.at = "soup";
  lot.holder = "line";
  b.assignments.set("line", { id: "soup-pass", worker: "line", phase: "deliver", station: "pass", progress: 0 });
  p.update(b);
  const stock = hotel.contentsKg, food = hotel.foodKg, water = hotel.waterKg;
  const upright: RigidPose = { p: [8, 9, 1.04], q: [0, 0, 0, 1] };
  const tilt = 0.21;
  p.accept("soup-pan", upright);
  p.advanceSoupCarry(b, "line", dt);
  expect(b.carriedSoupSpilledKg).toBe(0);
  p.accept("soup-pan", { p: upright.p, q: [Math.sin(tilt / 2), 0, 0, Math.cos(tilt / 2)] });
  p.advanceSoupCarry(b, "other", dt);
  expect(hotel.contentsKg).toBe(stock);
  for (let i = 0; i < 90; i++) p.advanceSoupCarry(b, "line", dt);
  const spilled = b.carriedSoupSpilledKg;
  expect(spilled).toBeGreaterThan(0.15);
  expect(lot.kg).toBe(hotel.contentsKg);
  expect(lot.kg + spilled).toBeCloseTo(stock, 10);
  expect((food - hotel.foodKg) / spilled).toBeCloseTo(food / stock, 10);
  expect((water - hotel.waterKg) / spilled).toBeCloseTo(water / stock, 10);
  const lostHeatJ = ((food - hotel.foodKg) * 3600 + (water - hotel.waterKg) * 4184) * hotel.temperatureC;
  expect(b.spilledSoupHeatJ).toBeCloseTo(lostHeatJ, 6);
  expect(b.portionsServed("soup")).toBe(0);
  p.accept("soup-pan", upright);
  for (let i = 0; i < 15; i++) p.advanceSoupCarry(b, "line", dt);
  expect(b.carriedSoupSpilledKg).toBe(spilled);
  // The rim also passes surplus liquid from a level, overfilled hotel.
  const capacity = new ServingPan(p.cargo.get("soup-pan")!).mouth.capacityKg;
  hotel.add(0, capacity + 0.3 - hotel.contentsKg, hotel.temperatureC);
  lot.kg = hotel.contentsKg;
  for (let i = 0; i < 90; i++) p.advanceSoupCarry(b, "line", dt);
  expect(b.carriedSoupSpilledKg - spilled).toBeGreaterThan(0.1);
  expect(hotel.contentsKg).toBeGreaterThanOrEqual(capacity - 1e-8);
  expect(lot.kg).toBe(hotel.contentsKg);
});

for (const aim of ["assigned", "neighbor", "counter", "cold"] as const) {
  test({
    assigned: "a GN tipped over the family bowl loses exactly the airborne and received soup and their sensible heat",
    neighbor: "a GN over the neighbouring family bowl fills that real bowl and earns zero assigned shares",
    counter: "a tipped GN held over bare counter spills the actual heel and credits zero guests",
    cold: "a cold GN still drains by gravity into its family bowl without earning a hot serving",
  }[aim], async () => {
    const p = await load(), b = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
    b.assignments.set("line", { worker: "line", id: "serve", phase: "collect", station: "pass", progress: 0 });
    // Isolate the final shallow heel in the original catalog vessel.
    b.soup.transferMixedKg(null, b.soup.contentsKg - 0.70);
    if (aim === "cold") b.soup.temperatureC = 42;
    b.lots["soup-pan"].kg = b.soup.contentsKg;
    p.update(b);
    const stock = b.soup.contentsKg, initialFood = b.soup.foodKg, initialWater = b.soup.waterKg;
    const pan = p.cargo.get("soup-pan")!, flow = new ServingPan(pan);
    expect(flow.discharge(stock, 1 / 30)).toEqual([]);
    expect(flow.retainedAt(pan.getWorldQuaternion(new Quaternion()))).toBeCloseTo(flow.mouth.capacityKg, 9);
    pan.quaternion.copy(new Quaternion().setFromAxisAngle(new Vector3(1, 0, -1).normalize(), 1.25));
    pan.updateMatrixWorld(true);
    const jets = flow.discharge(stock, 1 / 30);
    expect(jets.length).toBeGreaterThan(0);
    const jetKg = jets.reduce((sum, j) => sum + j.kg, 0);
    const at = jets.reduce((sum, j) => sum.addScaledVector(j.at, j.kg), new Vector3()).divideScalar(jetKg);
    const bowl = p.physical(b).find(o => o.id === "service-bowl-1")!.mesh;
    const mouth = bowl.localToWorld(new Vector3(0, 0.12, 0));
    const neighbor = p.physical(b).find(o => o.id === "service-bowl-2")!.mesh.localToWorld(new Vector3(0, 0.12, 0));
    if (aim === "neighbor") mouth.copy(neighbor);
    if (aim === "counter") {
      const across = neighbor.sub(mouth).cross(new Vector3(0, 1, 0)).normalize();
      mouth.addScaledVector(across, 0.45);
    }
    pan.position.add(mouth.sub(at));
    pan.updateMatrixWorld(true);
    let flightSeen = false;
    for (let i = 0; i < 600; i++) {
      const read = p.tools.soup.observe(i / 60, b.portionsServed("soup"), {
        held: false, dip: false, withdraw: false, floor: 0, level: 0, stockKg: b.soup.contentsKg,
      }, []);
      expect(b.receiveServingLadle("line", read)).toBe(true);
      flightSeen ||= read.airborneKg > 0;
    }
    const pass = b.soupAtPass, caught = b.familySoup.reduce((s, d) => s + d.contentsKg, 0);
    expect(flightSeen).toBe(true);
    expect(pass.tippedKg).toBeGreaterThan(0.25);
    expect(b.soup.contentsKg + 1e-8).toBeGreaterThanOrEqual(flow.retainedAt(pan.getWorldQuaternion(new Quaternion())));
    expect(pass.heldKg).toBe(0);
    expect(b.soup.contentsKg + pass.airborneKg + pass.spilledKg + caught).toBeCloseTo(stock, 9);
    if (aim === "counter") {
      expect(caught).toBe(0);
      expect(b.portionsServed("soup")).toBe(0);
      expect(pass.spilledKg).toBeGreaterThan(0.25);
      expect(b.servingSpilledHeatJ).toBeGreaterThan(65000);
    } else if (aim === "neighbor") {
      expect(b.familySoup[0]!.contentsKg).toBe(0);
      expect(b.familySoup[1]!.contentsKg).toBeGreaterThan(0.25);
      expect(pass.spilledKg).toBe(0);
      expect(b.portionsServed("soup")).toBe(0);
    } else {
      expect(b.familySoup[0]!.contentsKg).toBeGreaterThan(0.25);
      expect(pass.spilledKg).toBe(0);
      expect(b.familySoup[0]!.foodKg / caught).toBeCloseTo(initialFood / stock, 9);
      expect(b.familySoup[0]!.waterKg / caught).toBeCloseTo(initialWater / stock, 9);
      expect(b.familySoup[0]!.temperatureC).toBeCloseTo(b.soup.temperatureC, 8);
      if (aim === "cold") expect(b.portionsServed("soup")).toBe(0);
      else expect(b.portionsServed("soup")).toBeGreaterThan(0);
    }
  });
}
