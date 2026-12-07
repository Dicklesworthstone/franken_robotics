import { expect, test } from "bun:test";
import { type Object3D, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as kernel from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { SERVICE_GRASP, visibleSolids } from "./kitchen/meal_contacts";
import { GraspContacts } from "./kitchen/meal_grasp_contacts";
import { MealProps } from "./kitchen/meal_props";
import { stockpotOpening } from "./kitchen/meal_pour";
import { KitchenMealService, mealStations, minestroneIngredients } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { handModel } from "./kitchen/staff_hand_contacts";
import {
  type ContactPoint,
  kitchenLocalPoseFromThreeMatrix,
  type RigidPose,
  SpatialContactWorld,
  vesselAgentDef,
} from "./kitchen/spatial_contacts";

const read = (file: string) => Bun.file(new URL("../static/kitchen/" + file, import.meta.url));
kernel.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(kernel),
  scene = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const stations = mealStations(scene.fixtures), loader = new GLTFLoader(), dt = 1 / 32;
const charge = minestroneIngredients.pastaWaterKg;

/** Sweep the actual middle index phalanx into the actual original knob until two different loads are observed. */
function indexLoads(mesh: Object3D) {
  const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 }),
    grasp = new GraspContacts(world, SERVICE_GRASP);
  const worker = "cook",
    prop = "pasta-filler",
    finger = handModel("p50").bones.find((b) => b.name === "index_02_R")!;
  const origin: RigidPose = { p: [0, 0, 0], q: [0, 0, 0, 1] };
  mesh.updateWorldMatrix(true, true);
  world.registerAgent(vesselAgentDef(prop, [0, 0, 0], visibleSolids(mesh)));
  world.detachVessel(prop, kitchenLocalPoseFromThreeMatrix(mesh.matrixWorld));
  grasp.measure(prop, mesh);
  world.registerAgent({
    id: worker,
    kind: "human",
    links: [{ id: finger.name, shapes: [{ kind: "hull", points: finger.vertices }] }],
  });
  const center = new Vector3();
  for (const point of finger.vertices) center.add(new Vector3(...point));
  center.divideScalar(finger.vertices.length);
  const knob = mesh.getObjectByName("control_touch")!.parent!;
  const rest = knob.getWorldPosition(new Vector3()),
    axis = new Vector3(-1, 0, 0).transformDirection(mesh.matrixWorld);
  const at = (offset: number): RigidPose => {
    const p = rest.clone().addScaledVector(axis, offset);
    return { p: [p.x - center.x, -p.z - center.y, p.y - center.z], q: origin.q };
  };
  let previous = at(.055), light: ContactPoint | undefined, firm: ContactPoint | undefined;
  world.setAgentPose(worker, origin, { [finger.name]: previous });
  grasp.update(new Map([[worker, prop]]), new Map([[prop, null]]), {
    visuals: new Map(),
    saveWorkGrip: () => undefined,
  });
  for (let i = 1; i < 1600 && !firm; i++) {
    const next = at(.055 - i * .00005);
    const result = world.resolve([{
      id: worker,
      root: { from: origin, to: origin },
      links: { [finger.name]: { from: previous, to: next } },
    }]);
    previous = result.agents.get(worker)!.links[finger.name]!;
    grasp.observe();
    const c = grasp.staffControlContact(worker, prop);
    if (c && c.gap_m < -.00004) light ??= c;
    if (c && c.gap_m < -.00052) firm = c;
  }
  expect(light).toBeDefined();
  expect(firm).toBeDefined();
  return { light: light!, firm: firm! };
}
async function kitchen() {
  const batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  const props = await MealProps.load(
    stations,
    async (id) => (await loader.parseAsync(await read("meal/" + id + ".glb").arrayBuffer(), "")).scene,
  );
  const pot = props.physical(batch).find((p) => p.id === "stockpot-pasta")!.mesh,
    tap = props.root.getObjectByName("pasta-filler")!;
  const contacts = indexLoads(tap), filler = props.pastaFiller;
  const step = (contact?: ContactPoint, target = charge) => {
    filler.advance(dt, contact, target);
    const s = filler.snapshot();
    batch.receivePastaWater(s);
    return s;
  };
  return { batch, props, pot, tap, contacts, filler, step };
}

test("accepted index load meters the real nozzle; only fallen water and its supply enthalpy enter the 8 qt kettle", async () => {
  const { step, contacts, filler, batch, props } = await kitchen();
  batch.pastaKettle.temperatureC = 70;
  const ordinary = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  ordinary.pastaKettle.temperatureC = 70;
  ordinary.pastaKettle.add(0, charge, 18);
  expect(step().drawnKg).toBe(0);
  const first = step(contacts.light);
  expect(first.flowKgS).toBeGreaterThan(0);
  expect(first.airborneKg).toBeGreaterThan(0);
  expect(first.receivedKg).toBe(0);
  expect(batch.pastaKettle.waterKg).toBe(0);
  expect(batch.pastaKettle.temperatureC).toBe(70);
  const pressed = step(contacts.firm);
  expect(pressed.valveTravelM).toBeGreaterThan(first.valveTravelM);
  expect(pressed.flowKgS).toBeGreaterThan(first.flowKgS);
  expect(pressed.flowKgS).toBeCloseTo(2.2 * 3.785411784 / 60, 9);
  expect(props.root.getObjectByName("pasta water jet")!.visible).toBe(true);
  // A real release closes immediately. Water already beyond the nozzle keeps falling.
  const shut = step();
  expect(shut.flowKgS).toBe(0);
  expect(shut.valveTravelM).toBe(0);
  for (let i = 0; i < 12; i++) step();
  expect(filler.snapshot().receivedKg).toBeCloseTo(shut.drawnKg, 10);
  for (let i = 0; i < 1400; i++) step(contacts.firm);
  const final = step();
  expect(final.drawnKg).toBeCloseTo(charge, 10);
  expect(final.receivedKg).toBeCloseTo(charge, 10);
  expect(final.airborneKg).toBe(0);
  expect(final.spilledKg).toBe(0);
  expect(batch.pastaKettle.temperatureC).toBeCloseTo(ordinary.pastaKettle.temperatureC, 8);
  batch.receivePastaWater(final);
  expect(batch.pastaKettle.waterKg).toBeCloseTo(charge, 10);
  expect(() => batch.receivePastaWater({ ...final, receivedKg: 0 })).toThrow();
});

for (const obstacle of ["displaced", "covered", "lid on the table", "lid below the rim"] as const) {
  test("the actual jet and 8 qt vessel resolve a " + obstacle + " receiver", async () => {
    const { batch, pot, step, contacts } = await kitchen();
    const lid = stockpotOpening(pot, "8qt").lid;
    if (obstacle === "displaced") pot.position.x += .32;
    else {
      lid.visible = true;
      if (obstacle === "lid on the table") lid.position.x += .35;
      if (obstacle === "lid below the rim") lid.position.y -= .08;
    }
    const limit = .120;
    for (let i = 0; i < 55; i++) step(contacts.firm, limit);
    const s = step(undefined, limit);
    expect(s.drawnKg).toBeCloseTo(limit, 10);
    expect(s.airborneKg).toBe(0);
    const entered = obstacle === "lid on the table" || obstacle === "lid below the rim" ? limit : 0;
    expect(s.receivedKg).toBeCloseTo(entered, 10);
    expect(s.spilledKg).toBeCloseTo(limit - entered, 10);
    expect(batch.pastaKettle.waterKg).toBeCloseTo(entered, 10);
    if (obstacle === "covered") {
      lid.visible = false;
      for (let i = 0; i < 55; i++) step(contacts.firm, limit);
      const retry = step(undefined, limit);
      expect(retry.drawnKg).toBeCloseTo(2 * limit, 10);
      expect(retry.spilledKg).toBeCloseTo(limit, 10);
      expect(retry.receivedKg).toBeCloseTo(limit, 10);
      expect(batch.pastaKettle.waterKg).toBeCloseTo(limit, 10);
    }
  });
}

test("working the filler for the full charge cannot light a covered kettle; a fresh charge after uncovering it can", async () => {
  const { batch, pot, step, contacts } = await kitchen();
  const lid = stockpotOpening(pot, "8qt").lid;
  const worker = {
    id: "cook",
    role: "cook" as const,
    position: stations.pasta.approach,
    atDock: (a: { id: string }) => a.id === "water",
    handReady: (a: { id: string }) => a.id === "water",
  };
  batch.assignments.set(worker.id, {
    id: "water",
    worker: worker.id,
    station: "pasta",
    phase: "collect",
    progress: 0,
  });
  lid.visible = true;
  for (let i = 0; i < 1500; i++) {
    step(contacts.firm);
    batch.advance(dt, [worker], "measured");
  }
  expect(batch.pastaFill!.spilledKg).toBeCloseTo(charge, 9);
  expect(batch.remainingWorkS(batch.assignments.get(worker.id)!)).toBe(0);
  expect(batch.pastaFill!.flowKgS).toBe(0);
  expect(batch.pastaKettle.waterKg).toBe(0);
  expect(batch.completed.has("water")).toBe(false);
  expect(batch.pastaKettle.burner().gasJ).toBe(0);
  step();
  batch.advance(dt, [worker], "measured");
  lid.visible = false;
  for (let i = 0; i < 1500; i++) {
    step(contacts.firm);
    batch.advance(dt, [worker], "measured");
  }
  expect(batch.pastaFill!.receivedKg).toBeCloseTo(charge, 9);
  expect(batch.pastaFill!.drawnKg).toBeCloseTo(2 * charge, 9);
  expect(batch.completed.has("water")).toBe(true);
  expect(batch.pastaKettle.burner().gasJ).toBeGreaterThan(0);
});

test("the finite jet splits at a facet of the catalog rim", async () => {
  const { pot, tap, contacts, step } = await kitchen();
  const opening = stockpotOpening(pot, "8qt");
  const nozzle = tap.getObjectByName("pasta filler outlet")!;
  const axis = pot.localToWorld(new Vector3(Math.cos(Math.PI / 20), 0, Math.sin(Math.PI / 20))).sub(
    pot.getWorldPosition(new Vector3()),
  ).normalize();
  const jet = nozzle.getWorldPosition(new Vector3());
  pot.position.x += jet.x - opening.mouth.x - axis.x * opening.apothem;
  pot.position.z += jet.z - opening.mouth.z - axis.z * opening.apothem;
  for (let i = 0; i < 55; i++) step(contacts.firm, .120);
  const s = step(undefined, .120);
  expect(s.drawnKg).toBeCloseTo(.120, 10);
  expect(s.spilledKg).toBeCloseTo(.060, 8);
  expect(s.receivedKg).toBeCloseTo(.060, 8);
  expect(s.airborneKg).toBe(0);
});
