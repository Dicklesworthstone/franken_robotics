import { expect, test } from "bun:test";
import { Box3, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { flatHotelSeat, levelHotelAtCorner, ServingPan, ServingPanAction } from "./kitchen/serving_pan";
import { bowlAperture, servingOrientation } from "./kitchen/serving_ladle";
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

test("the empty hotel levels about its contacting corner without dragging it across or into the pass", async () => {
  const props = await load(), hotel = props.cargo.get("soup-pan")!;
  const shell = hotel.getObjectByName("asset_nsf_hotel_pan_half_4in") as Mesh;
  shell.geometry.computeBoundingBox();
  const box = shell.geometry.boundingBox!, feet: Vector3[] = [];
  for (const x of [box.min.x,box.max.x]) for (const z of [box.min.z,box.max.z]) {
    feet.push(hotel.worldToLocal(shell.localToWorld(new Vector3(x,box.min.y,z))));
  }
  // The P95's accepted final pose after serving all 25 guests from raw ingredients.
  const here = {origin:new Vector3(5.39210812,.916551113,-13.93607727),
    q:new Quaternion(.003350254,.724030468,.000697775,.689759502).normalize()};
  const tabletop = stations.pass.work[2];
  const at = (pose: typeof here) => feet.map(p => p.clone().applyQuaternion(pose.q).add(pose.origin));
  const before = at(here), pivot = before.reduce((i,p,k) => p.y < before[i]!.y ? k : i, 0);
  expect(before[pivot]!.y - tabletop).toBeLessThan(.002);
  expect(Math.max(...before.map(p=>p.y)) - tabletop).toBeGreaterThan(.003);
  const leveled = levelHotelAtCorner(here,feet,tabletop)!;
  const after = at(leveled);
  expect(new Vector3(after[pivot]!.x,0,after[pivot]!.z).distanceTo(
    new Vector3(before[pivot]!.x,0,before[pivot]!.z))).toBeLessThan(1e-8);
  for (const p of after) expect(p.y - tabletop).toBeCloseTo(.003, 7);
  expect(levelHotelAtCorner(leveled,feet,tabletop)).toBeUndefined();
  expect(levelHotelAtCorner({...here,origin:here.origin.clone().add(new Vector3(0,.10,0))},feet,tabletop)).toBeUndefined();
});

test("a low corner arrested after the last lowering command gives the cook a new wrist target", async () => {
  const props = await load(), hotel = props.cargo.get("soup-pan")!;
  const flat = new Quaternion(0, .72195565254, 0, .69193932954).normalize();
  hotel.position.set(5.39315122534, .915, -13.93597709137);
  hotel.quaternion.copy(flat);
  const action = new ServingPanAction(hotel, [], "line", stations.pass);
  // Restore the last command and the measured rejected descent of the two-cook service.
  Object.assign(action, { phase: "seat", waypoint: action["seat"] });
  hotel.position.set(5.39210812027, .91655111272, -13.93607726920);
  hotel.quaternion.set(.00335025398, .72403046816, .00069777515, .68975950163).normalize();
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const crew = new KitchenStaffCrew(rigs), hands = action["carry"].grips();
  const workPoint = (v: Vector3) => ({ x: v.x, y: -v.z, z: v.y });
  const stance = { x: 5.1837, y: 13.4265, yaw: Math.PI / 2 };
  crew.dispatch({staff_id: "line", seq: 1, preset: "p95", at: stance, goal: stance,
    activity: "prep", gesture: "touch", carry_hand: "both", work_point: workPoint(hands.right),
    left_work_point: workPoint(hands.left)});
  for (let i = 0; i < 120; i++) crew.step(1/30);
  const frame = crew.frames()[0]!;
  expect(frame.phase).toBe("working");
  expect(action["carry"].atGrip(frame)).toBe(true);
  const before = action.plan(25);
  action.update(frame, 25, 0, 0, 0, () => false);
  const after = action.plan(25);
  expect(after.key).not.toBe(before.key);
  expect(after.target.y).toBeGreaterThan(before.target.y + .001);
  expect(after.leftTarget.y).toBeGreaterThan(before.leftTarget.y + .001);
  expect(action.step).toBe("seat");
});

test("ServingPanAction.update() rejects non-finite inputs and guards ordinal >= 25 in level without OOB bowl indexing", async () => {
  const props = await load();
  props.update(new KitchenMealService(stations, lab, "human", "minestrone", "pass"));
  const { source, bowls, obstructions } = props.tools["geometry"].soupServing(24);
  const action = new ServingPanAction(source, bowls.map(bowlAperture), "line", stations.pass, undefined, obstructions);
  Object.assign(action, { phase: "pour", dish: 4, stockKg: 0.25, pourAngle: 0.6, lastMeter: 10 });
  const levelPose = action["atBowl"](0);
  source.position.copy(levelPose.origin);
  source.quaternion.copy(levelPose.q);
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const crew = new KitchenStaffCrew(rigs);
  const hands = action["carry"].grips();
  const point = (v: Vector3) => ({ x: v.x, y: -v.z, z: v.y });
  const stance = { x: 6.122782, y: 13.428833, yaw: Math.PI / 2 };
  crew.dispatch({
    staff_id: "line", seq: 1, preset: "p95", at: stance, goal: stance, activity: "prep",
    gesture: "touch", carry_hand: "both", work_point: point(hands.right), left_work_point: point(hands.left),
  });
  for (let i = 0; i < 60; i++) crew.step(1 / 30);
  const frame = crew.frames()[0]!;
  expect(action["carry"].atGrip(frame)).toBe(true);

  // Non-finite inputs must not latch lastMeter = Infinity/NaN or poison stockKg/pourAngle.
  action.update({ ...frame, time_s: Number.POSITIVE_INFINITY }, 24, 0, 0.25, 0.1);
  action.update({ ...frame, time_s: Number.NaN }, 24, 0, 0.25, 0.1);
  action.update(frame, 24, Number.NaN, 0.25, 0.1);
  action.update(frame, 24, 0, Number.NaN, 0.1);
  action.update(frame, 24, 0, 0.25, Number.POSITIVE_INFINITY);
  expect(action["lastMeter"]).toBe(10);
  expect(action["stockKg"]).toBe(0.25);
  expect(action["pourAngle"]).toBe(0.6);

  // Reaching level with ordinal >= 25 even if returning was false must switch to "return" (never index bowls[5]).
  Object.assign(action, { phase: "level", returning: false, dish: 4 });
  const levelGoal = action["atBowl"](0);
  source.position.copy(levelGoal.origin);
  source.quaternion.copy(levelGoal.q);
  source.updateMatrixWorld(true);
  const levelHands = action["carry"].grips();
  crew.dispatch({
    staff_id: "line", seq: 2, preset: "p95", at: stance, goal: stance, activity: "prep",
    gesture: "touch", carry_hand: "both", work_point: point(levelHands.right), left_work_point: point(levelHands.left),
  });
  for (let i = 0; i < 60; i++) crew.step(1 / 30);
  const levelFrame = crew.frames()[0]!;
  expect(action["carry"].atGrip(levelFrame)).toBe(true);
  Object.assign(action, { waypoint: levelGoal });
  action.update({ ...levelFrame, time_s: 11 }, 25, 0, 0, 0);
  expect(action.step).toBe("return");
  expect(() => action.plan(25)).not.toThrow();
});

for (const hz of [30, 32]) {
  test(`the two-handed hotel pours the shallow soup remaining at family four at ${hz} Hz`, async () => {
    const props = await load();
    props.update(new KitchenMealService(stations, lab, "human", "minestrone", "pass"));
    const { source, bowls, obstructions } = props.tools["geometry"].soupServing(18);
    // The raw shift had served 18 guests. Its hand-delivered hotel tilted up
    // to 0.0527 rad in transit and the fourth receiver already contained pasta.
    const stockKg = 1.4836070994, familyNeedKg = 0.4157696859;
    const platedKg = [1.426, 1.426, 1.426, 1.0101493859, 0.3580816583];
    source.quaternion.setFromAxisAngle(new Vector3(0, 1, 0), Math.PI / 2 + 0.05)
      .multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), -0.025));
    const action = new ServingPanAction(source, bowls.map(bowlAperture), "line", stations.pass, undefined, obstructions);
    Object.assign(action, {phase: "over-bowl", dish: 3, stockKg});
    const start = action["atBowl"](0);
    source.position.copy(start.origin);
    source.quaternion.copy(start.q);
    const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
    const crew = new KitchenStaffCrew(rigs), dt = 1 / hz;
    const stance = {x: 6.122782, y: 13.428833, yaw: Math.PI / 2};
    const point = (v: Vector3) => ({x: v.x, y: -v.z, z: v.y});
    let seq = 0;
    const reach = (right: Vector3, left: Vector3) => crew.dispatch({
      staff_id: "line", seq: ++seq, preset: "p95", at: stance, goal: stance, activity: "prep",
      gesture: "touch", carry_hand: "both", work_point: point(right), left_work_point: point(left),
    });
    const sites = action["carry"].grips();
    reach(sites.right, sites.left);
    for (let i = 0; i < 2 * hz; i++) crew.step(dt);
    expect(action["carry"].atGrip(crew.frames()[0]!)).toBe(true);
    let reading = props.tools.soup.reading(18), key = "", peakRateKgS = 0;
    for (let i = 0; i < 14 * hz; i++) {
      const frame = crew.frames()[0]!, remaining = stockKg - reading.withdrawnKg;
      action.update(frame, 18, reading.airborneKg, remaining, familyNeedKg - reading.settledKgByBowl[3]!);
      const plan = action.plan(18);
      // Keep both accepted hands fixed for the first second despite the pour command.
      if (i >= hz && plan.key !== key) { reach(plan.target, plan.leftTarget); key = plan.key; }
      const proposals = crew.propose(dt);
      const motion = action.physical(proposals).motion!;
      action.accept(motion.to);
      crew.commit("line", proposals[0]!.to);
      const next = props.tools.soup.observe(crew.frames()[0]!.time_s, 18, {
        held: false, dip: false, withdraw: false, floor: 0, level: 0, stockKg: remaining,
      }, platedKg);
      peakRateKgS = Math.max(peakRateKgS, (next.withdrawnKg - reading.withdrawnKg) / dt);
      reading = next;
      if (i === hz - 1) expect(reading.tippedKg).toBe(0);
    }
    expect(peakRateKgS).toBeGreaterThan(0.045);
    expect(reading.settledKgByBowl[3]!).toBeGreaterThan(0.3);
    expect(reading.landedKg).toBe(reading.settledKgByBowl[3]!);
    expect(reading.spilledKg).toBe(0);
    expect(reading.withdrawnKg).toBeCloseTo(reading.landedKg + reading.airborneKg, 9);
  });
}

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
