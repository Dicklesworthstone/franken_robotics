import {beforeAll, expect, test} from "bun:test";
import {InstancedMesh, Matrix4, Scene, TorusGeometry, Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {CommissaryFleetController, manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {parseStaffManifest} from "./kitchen/kitchen_staff";
import {MealProps} from "./kitchen/meal_props";
import {KitchenMealService, mealStations} from "./kitchen/meal_service";
import {ServiceContacts, type MovingFixtures} from "./kitchen/meal_contacts";
import type {RigidPose} from "./kitchen/spatial_contacts";
import {measureKitchenLab, withColdChain} from "./kitchen/meal_thermal";
import {MealWorkcell} from "./kitchen/meal_workcell";
import * as heat from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
const read = (p: string) => Bun.file(new URL(p, dir));
const load = async (p: string) => (await loader.parseAsync(await read(p).arrayBuffer(), "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const station = mealStations(manifest.fixtures), rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
const {createKitchenMovers, addRichKitchenProps} = await import(new URL("kitchen_scene.mjs", dir).href);
heat.initSync({module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
// The walk-ins run on FrankenSim's cold-room twin.
const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href);
cold.initSync({module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer()});
const lab = withColdChain(measureKitchenLab(heat), cold);
beforeAll(async () => {expect(await initKitchenWasm()).toBeTruthy();});

// Sample material lying strictly inside the rendered, faceted noodle. These
// inscribed spheres are independent of the solver's enclosing band spheres.
function flightClearance(mesh: InstancedMesh<TorusGeometry>) {
  const {radius, tube, arc, tubularSegments, radialSegments} = mesh.geometry.parameters;
  const ring = (k:number) => new Vector3(radius*Math.cos(k*arc/tubularSegments),radius*Math.sin(k*arc/tubularSegments),0);
  const local: Vector3[] = [];
  for (let k=1;k<tubularSegments-1;k++) local.push(ring(k).lerp(ring(k+1),0.5));
  const inside = tube*Math.cos(Math.PI/radialSegments)*Math.cos(arc/(2*tubularSegments));
  const pieces: Vector3[][] = [], matrix = new Matrix4();
  for (let i=0;i<mesh.count;i++) {
    mesh.getMatrixAt(i,matrix); pieces.push(local.map(p=>p.clone().applyMatrix4(matrix)));
  }
  let gap = Infinity;
  for (let i=0;i<pieces.length;i++) for (let j=0;j<i;j++) for (const a of pieces[i]!) for (const b of pieces[j]!) {
    gap = Math.min(gap,a.distanceTo(b)-2*inside);
  }
  return gap;
}

async function openServingPass() {
  const batch = new KitchenMealService(station, lab, "human", "soup-and-broccoli", "pass");
  const room = await load("assets/commissary_catering_3200.glb"), scene = new Scene();
  const {installEquipmentContacts} = await import(new URL("equipment.mjs", dir).href);
  installEquipmentContacts(room, manifest, await load("fixtures/equipment_contacts.glb"));
  const movers: MovingFixtures = createKitchenMovers(room, manifest), cad = new KitchenCadFleet();
  scene.add(room, movers.rack, cad.group);
  const shell = manifest.room_shell;
  const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
  const contacts = new ServiceContacts(room, movers, equipment, manifest.fixtures);
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
  const props = await MealProps.load(station, id => load("meal/" + id + ".glb"));
  const cell = new MealWorkcell({scene, controller: fleet, contacts, cadFleet: cad, manifest}, station, rigs, lab, props);
  cell.start("human", "soup-and-broccoli", batch);
  return {batch, fleet, props, cell, contacts};
}

// Both cases start at the public cooked-inventory opening. The P50 cook still has to walk,
// grip the original steel, immerse it, clear the GN and roll it over the table.
for (const moved of [false, true]) {
  test(moved ? "moving the real ceramic after release makes an unfunded macaroni share spill" :
    "the real cook delivers a funded macaroni share after visible gravitational flight and ceramic contact", async () => {
    const {batch, fleet, props, cell, contacts} = await openServingPass();
    const bowl = props.physical(batch).find(p => p.id === "service-bowl-1")!.mesh;
    const oldFill = bowl.getObjectByName("pasta-in-bowl") as InstancedMesh;
    const steel = props.physical(batch).find(p => p.id === "service-ladle")!.mesh;
    const rim = steel.getObjectByName("pour_target")!;
    const cooked = props.tools.pasta.root.getObjectByName("cooked macaroni at the family bowls") as InstancedMesh;
    const flight = props.tools.pasta.root.getObjectByName("macaroni in flight") as InstancedMesh<TorusGeometry>;
    expect(cooked.geometry).toBe(props.pastaDrain.cookedElbows.geometry);
    const sourceCount = props.pastaDrain.cookedElbows.count;
    expect(sourceCount).toBe(768);
    const stock = batch.pasta.contentsKg, dt = 1 / 30, m = new Matrix4(), vertex = new Vector3();
    let packet = fleet.snapshot(), peakHeld = 0, peakAir = 0, sawMovingSteel = false, shifted = false;
    const bowlFloorY = bowl.getWorldPosition(new Vector3()).y;
    let minY = Infinity, maxY = -Infinity, frames = 0, closestTubes = Infinity;
    let firstDischargingRim: Vector3 | undefined, spreadM = 0;
    for (let tick = 0; tick < 30 / dt; tick++) {
      cell.beforeStep(dt, packet);
      packet = fleet.step(dt, {source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0});
      cell.afterStep(packet);
      cell.syncVisuals();
      const r = batch.pastaAtPass;
      if (!r) continue;
      const bowls = r.settledKgByBowl.reduce((a, b) => a + b, 0);
      expect(batch.pasta.contentsKg + r.heldKg + r.airborneKg + bowls + r.spilledKg).toBeCloseTo(stock, 8);
      expect(batch.pastaInLadle.contentsKg).toBeCloseTo(r.heldKg, 8);
      expect(batch.pastaInFlight.contentsKg).toBeCloseTo(r.airborneKg, 8);
      expect(oldFill.count).toBe(0);
      const held = rim.getObjectByName("spoonful-pasta") as InstancedMesh | undefined;
      expect(props.pastaDrain.cookedElbows.count + (held?.count ?? 0) + flight.count + cooked.count).toBe(sourceCount);
      if (flight.count > 1) closestTubes = Math.min(closestTubes,flightClearance(flight));
      peakHeld = Math.max(peakHeld, r.heldKg); peakAir = Math.max(peakAir, r.airborneKg);
      if (bowls > 0 && r.heldKg > 0) {
        const at = bowl.worldToLocal(rim.getWorldPosition(new Vector3()));
        firstDischargingRim ??= at;
        spreadM = Math.max(spreadM, Math.hypot(at.x - firstDischargingRim.x, at.z - firstDischargingRim.z));
      }
      if (r.heldKg > 0) {
        expect(held?.geometry).toBe(cooked.geometry);
        expect(held!.count).toBeGreaterThan(0);
        sawMovingSteel ||= Boolean(contacts.last?.agents.get("chef-prep")?.carried["service-ladle"]);
      }
      if (r.airborneKg > 1e-7 && !bowls) {
        expect(batch.portionsServed("pasta")).toBe(0);
        for (let i = 0; i < flight.count; i++) {
          flight.getMatrixAt(i,m); vertex.setFromMatrixPosition(m);
          expect(vertex.toArray().every(Number.isFinite)).toBe(true);
          minY = Math.min(minY,vertex.y); maxY = Math.max(maxY,vertex.y);
        }
        frames++;
        // Put the dish beneath the stainless table. The hand can finish its accepted
        // pour, but the real tabletop now intercepts it before it can reach ceramic.
        if (moved && !shifted) { bowl.position.y -= 0.55; bowl.updateWorldMatrix(true, true); shifted = true; }
      }
      if (r.heldKg < 1e-8 && r.airborneKg < 1e-8) break;
    }
    expect(sawMovingSteel).toBe(true);
    expect(peakHeld).toBeCloseTo(stock / 25, 8);
    // The narrowing steel outlet meters the elbows: multiple pieces fly, while their neighbours still occupy the cup.
    expect(peakAir).toBeGreaterThan(stock / 768);
    expect(peakAir).toBeLessThan(peakHeld);
    expect(frames).toBeGreaterThan(2);
    expect(maxY).toBeGreaterThan(bowlFloorY + 0.11); expect(maxY - minY).toBeGreaterThan(0.07);
    const receipt = batch.pastaAtPass!;
    expect(receipt.airborneKg + receipt.heldKg).toBeLessThan(1e-8);
    for (let i = 0; i < cooked.count; i++) {
      cooked.getMatrixAt(i,m);
      expect(m.determinant()).toBeCloseTo(1,5);
    }
    if (moved) {
      expect(shifted).toBe(true);
      expect(batch.portionsServed("pasta")).toBe(0);
      expect(batch.familyPasta[0]!.contentsKg).toBe(0);
      expect(receipt.settledKgByBowl.every(kg => kg === 0)).toBe(true);
      expect(receipt.spilledKg).toBeCloseTo(stock / 25, 8);
      expect(batch.servingPastaSpilledHeatJ).toBeGreaterThan(0);
    } else {
      // The gripped outlet moves by more than a whole macaroni diameter while
      // some of this spoonful is in the dish and some is still in the steel.
      const {radius, tube} = flight.geometry.parameters;
      expect(spreadM).toBeGreaterThan(2 * (radius + tube));
      expect(batch.portionsServed("pasta")).toBe(1);
      expect(receipt.spilledKg).toBe(0);
      expect(batch.dishes[0]!.pastaKg).toBeCloseTo(stock / 25, 8);
      expect(batch.familyPasta[0]!.temperatureC).toBeGreaterThan(60);
      expect(closestTubes).toBeLessThan(0.004);
      expect(closestTubes).toBeGreaterThan(-0.00001);
    }
  }, 90000);
}

test("a P50 rolls the actual drained macaroni into all five family bowls from a delivered hotel at 32 Hz", async () => {
  const {batch, fleet, props, cell, contacts} = await openServingPass();
  // The loaded pan's measured resting pose on prep-4 in the three-camera raw service.
  const seat: RigidPose = {p:[5.74992339377742,13.903919800537793,.9147837919539832],
    q:[-.0006758362819689767,.0004416393494515217,.7102925257989442,.7039061556728717]};
  props.accept("pasta-pan", seat);
  const stock = batch.pasta.contentsKg, source = props.pastaDrain.cookedElbows;
  const originalCount = source.count, dt = 1/32;
  let packet = fleet.snapshot(), supported = false;
  for (let tick = 0; tick < 280/dt && batch.portionsServed("pasta") < 25; tick++) {
    cell.beforeStep(dt, packet);
    packet = fleet.step(dt, {source:"idle", frame_seq:0, latency_ms:0, collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0});
    cell.afterStep(packet);
    cell.syncVisuals();
    if (tick === 0) supported = contacts.world.restingSupport("pasta-pan", seat, "fx_preptable_prep_4", .002, .88) !== null;
    if (batch.pastaAtPass?.spilledKg) break;
  }
  expect(supported).toBe(true);
  expect(batch.pastaAtPass?.spilledKg).toBe(0);
  expect(batch.portionsServed("pasta")).toBe(25);
  expect(batch.pasta.contentsKg + batch.pastaInLadle.contentsKg + batch.pastaInFlight.contentsKg).toBeLessThan(1e-8);
  for (const dish of batch.familyPasta) expect(dish.contentsKg).toBeCloseTo(stock/5, 8);
  const served = props.tools.pasta.root.getObjectByName("cooked macaroni at the family bowls") as InstancedMesh;
  expect(source.count).toBe(0);
  expect(served.count).toBe(originalCount);
}, 180000);
