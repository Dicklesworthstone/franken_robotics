import { expect, test } from "bun:test";
import { Box3, Group, Mesh, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, SERVICE_GRASP, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { GraspContacts } from "./kitchen/meal_grasp_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { stockpotOpening } from "./kitchen/meal_pour";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type MealAssignment, type MealWorker } from "./kitchen/meal_service";
import { measureKitchenLab, withRangeBurners } from "./kitchen/meal_thermal";
import { kitchenLocalPoseFromThreeMatrix, meshSolids, planarPose, SpatialContactWorld, staffAgentDef, staffProposal, vesselAgentDef, type RigidPose } from "./kitchen/spatial_contacts";
import { StockpotFinish } from "./kitchen/stockpot_finish";

const dir = new URL("../static/kitchen/", import.meta.url);
const data = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader();
const model = async (p: string) => (await loader.parseAsync(await data(p).arrayBuffer(), "")).scene;
const manifest = await data("assets/commissary_catering_3200.scene3d.v1.json").json();
const st = mealStations(manifest.fixtures),
  rig = parseStaffManifest(await data("staff/staff_rig_manifest.json").json());
const room = manifestFromKitchenFiles(
  await data("assets/commissary_catering_3200.site_metadata.json").json(),
  manifest,
);
engine.initSync({ module: await data("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const kitchenScene: {
  createKitchenMovers: (g: Group, m: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
function thermalJ(b: KitchenMealService) {
  return ([[b.soupKettle, 2.2], [b.soupLadle, 0.18], [b.soupInFlight, 0], [b.soupHotel, 0.65]] as const)
    .reduce(
      (j, [pot, steel]) => {
        return j + (steel * 500 + pot.foodKg * 3600 + pot.waterKg * 4184) * pot.temperatureC;
      },
      0,
    );
}

test("a cook clears only a GN still on the kettle and feels the measured mass of its empty chute and carrier", async () => {
  const props = await MealProps.load(st, id => model("meal/" + id + ".glb"));
  const batch = new KitchenMealService(st, lab, "human");
  const lot = batch.lots.produce, id = "clear-rim";
  lot.kg = 0;
  lot.at = "dish-return";
  batch.completed.add("knife");
  props.vegetablePour.stockEmpty();
  props.update(batch);
  const finish = props.soupTransfer["finish"];
  expect(finish.plan("p50").key).toContain("/retreat-aisle/");
  expect(finish.owns("produce")).toBe(false);
  expect(finish.physical(id, []).some(p => p.id === "produce")).toBe(false);
  finish.reset();

  const source = props.vegetablePour.parkedPose();
  props.accept("produce", source);
  const plan = finish.plan("p50");
  expect(plan.key).toContain("/take-tray/");
  expect(finish.load(0)).toBeNull();
  const crew = new KitchenStaffCrew(rig), dt = 1 / 30;
  const at = {x:plan.stancePoint.x, y:-plan.stancePoint.z, yaw:st.soup.yaw};
  crew.dispatch({staff_id:id, preset:"p50", seq:1, at, goal:at, activity:"prep", gesture:"touch",
    carry_hand:"right", work_point:{x:plan.target.x, y:-plan.target.z, z:plan.target.y}});
  for(let i=0; i<90 && !finish.plan().held; i++)finish.update(crew.step(dt)[0]!, 0, dt, 0);
  expect(finish.plan().key).toContain("/lift-tray/");
  const held = finish.load(0)!;
  lot.holder = id;
  const ordinary = props.loadFor(batch, id)!;
  expect(held.kg).toBeGreaterThan(2);
  expect(held.kg).toBeCloseTo(ordinary.kg, 9);
  expect(held.centre.distanceTo(ordinary.centre)).toBeLessThan(1e-9);
  expect(held.size_m).toEqual(ordinary.size_m!);
  const shifted = {...source, p:[source.p[0]-.1, source.p[1], source.p[2]+.08] as [number,number,number]};
  expect(finish.accept("produce", shifted)).toBe(true);
  expect(finish.load(0)!.centre.distanceTo(held.centre.clone().add(new Vector3(-.1,.08,0)))).toBeLessThan(1e-9);
});

test("the rolled kettle lip bounds the real heel as the two loop handles rotate", async () => {
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const batch = new KitchenMealService(st, lab, "human");
  const mesh = props.physical(batch).find((p) => p.id === "stockpot-soup")!.mesh;
  const kettle = new StockpotFinish(mesh), wet = 3.6876151600669553;
  const normal = kettle.fluid(wet), floor = kettle.opening.fixtureFloor + .012;
  const area = 10 * kettle.radius ** 2 * Math.sin(Math.PI / 10);
  expect(normal.level - floor).toBeCloseTo(wet / (1000 * area), 6);
  expect(normal.centre.y - floor).toBeCloseTo((normal.level - floor) / 2, 6);
  const pin = kettle.opening.mouth.clone(), heights: number[] = [];
  let capacity = Infinity;
  for (const angle of [0, .2, .6, .9, 1.1, 1.3, 1.48, Math.PI / 2 - .012]) {
    const pose = kettle.over(pin, angle), hands = kettle.hands(pose), fluid = kettle.fluid(wet, pose);
    heights.push(hands.leftTarget.y - hands.target.y);
    expect(fluid.capacityKg).toBeLessThanOrEqual(capacity + 1e-7);
    capacity = fluid.capacityKg;
    expect(fluid.edge.distanceTo(pin)).toBeLessThan(1e-7);
  }
  expect(heights.at(-1)!).toBeGreaterThan(.35);
  expect(capacity).toBeGreaterThan(0);
  expect(capacity).toBeLessThan(.060);
});

test("KettleFinishAction.reset restores default p50 preset and update follows f.preset", async () => {
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const batch = new KitchenMealService(st, lab, "human");
  batch.lots.produce.kg = 0;
  batch.lots.produce.at = "dish-return";
  batch.completed.add("knife");
  props.vegetablePour.stockEmpty();
  props.update(batch);
  const finish = props.soupTransfer["finish"];

  // Advance both p50 and p95 to the open-handles stage where gripFrame wrist flex differs sharply.
  const p50Baseline = finish.plan("p50");
  finish.reset();
  finish.plan("p95");
  finish.reset();
  const afterResetDefault = finish.plan();
  expect(afterResetDefault.key).toBe(p50Baseline.key);
  expect(afterResetDefault.target.distanceTo(p50Baseline.target)).toBeLessThan(1e-9);
  expect(afterResetDefault.stancePoint.distanceTo(p50Baseline.stancePoint)).toBeLessThan(1e-9);

  // Calling update() with a p95 StaffFrame after reset() must switch finish's preset to p95 rather than keeping p50.
  const crew = new KitchenStaffCrew(rig);
  const at = { x: p50Baseline.stancePoint.x, y: -p50Baseline.stancePoint.z, yaw: st.soup.yaw };
  crew.dispatch({
    staff_id: "chef-line",
    preset: "p95",
    seq: 1,
    at,
    goal: at,
    activity: "prep",
    gesture: "touch",
    carry_hand: "both",
    work_point: { x: p50Baseline.target.x, y: -p50Baseline.target.z, z: p50Baseline.target.y },
  });
  const p95Frame = crew.step(1 / 30)[0]!;
  expect(p95Frame.preset).toBe("p95");
  finish.update(p95Frame, 0, 1 / 30, 0);
  const afterP95Update = finish.plan();
  const freshP95 = finish.plan("p95");
  expect(afterP95Update.target.distanceTo(freshP95.target)).toBeLessThan(1e-9);
  expect(afterP95Update.stancePoint.distanceTo(freshP95.stancePoint)).toBeLessThan(1e-9);
  expect(afterP95Update.gripFrame).toEqual(freshP95.gripFrame);
});

test.each(["native burner", "calibrated burner"])("the lit soup ring follows the stockpot through a blocked lift, carry and return (%s)", async (burner) => {
  let measured = lab;
  if (burner === "native burner") {
    const twin = await import(new URL("twin/frob_kitchen_twin.js", dir).href);
    twin.initSync({ module: await data("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
    measured = withRangeBurners(lab, twin);
  }
  const batch = new KitchenMealService(st, measured, "human");
  batch.completed.add("load-veg");
  batch.completed.add("beans-in");
  batch.soupKettle.add(1, 3, 84);
  const a: MealAssignment = { id: "probe", worker: "cook", phase: "collect", station: "soup", progress: 0 };
  batch.assignments.set(a.worker, a);
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const transfer = props.soupTransfer, kettle = transfer["finish"].kettle;
  transfer.plan(batch, a, "p50");
  const world = new SpatialContactWorld({ skin_m: .0015, slideIterations: 0 });
  const body = kettle.opening.body, local = kettle.pot.matrixWorld.clone().invert().multiply(body.matrixWorld);
  world.registerAgent({ id: kettle.id, kind: "vessel", links: [{ id: "shell", shapes: meshSolids(body, local) }] });
  world.setAgentPose(kettle.id, kettle.initial);
  function move(to: RigidPose) {
    const frame = world.resolve([{ id: kettle.id, root: { from: kettle.pose(), to }, links: {} }]).agents.get(kettle.id);
    if (!frame) throw new Error("Missing stockpot contact result");
    kettle.accept(frame.root);
    return frame;
  }
  function run() {
    expect(batch.receiveSoupLadle(a.worker, transfer.snapshot())).toBe(true);
    const pot = batch.soupKettle, startHeat = pot.suppliedJ, startGas = pot.burner().gasJ, startC = pot.temperatureC;
    batch.advance(2, [], "measured");
    return { panJ: pot.suppliedJ - startHeat, gasJ: pot.burner().gasJ - startGas, riseC: pot.temperatureC - startC };
  }
  const seated = run();
  expect(seated.panJ).toBeGreaterThan(0);
  expect(seated.gasJ).toBeGreaterThan(seated.panJ);
  const raised = kettle.translated(new Vector3(0, .085, 0));
  const [x, y] = kettle.initial.p, top = new Box3().setFromObject(body, true).max.y;
  world.addFixture("overhead bracket", [{ shape: { kind: "box", c: [x, y, top + .0065], half: [.25, .25, .005] } }]);
  const blocked = move(raised);
  expect(blocked.contacts.some(c => c.b.fixture === "overhead bracket")).toBe(true);
  expect(blocked.root.p[2] - kettle.initial.p[2]).toBeLessThan(world.skin);
  expect(run().panJ).toBeGreaterThan(0);
  world.removeFixture("overhead bracket");
  expect(move(raised).fraction).toBe(1);
  const lifted = run();
  expect(lifted.panJ).toBe(0);
  expect(lifted.gasJ).toBeCloseTo(seated.gasJ, 6);
  expect(lifted.riseC).toBeLessThan(0);
  const { kettleOnRing, ...massOnly } = transfer.snapshot();
  expect(kettleOnRing).toBe(false);
  expect(batch.receiveSoupLadle(a.worker, massOnly)).toBe(true);
  const lastHeat = batch.soupKettle.suppliedJ;
  batch.advance(1, [], "measured");
  expect(batch.soupKettle.suppliedJ).toBe(lastHeat);
  // It can also rest at grate height entirely beside the burner.
  expect(move(kettle.translated(new Vector3(.42, 0, 0))).fraction).toBe(1);
  expect(run().panJ).toBe(0);
  // Slightly off-centre, the returned base still covers the whole burner.
  expect(move(kettle.translated(new Vector3(.025, 0, 0))).fraction).toBe(1);
  const returned = run();
  expect(returned.panJ).toBeGreaterThan(0);
  expect(returned.riseC).toBeGreaterThan(0);
  batch.completed.add("probe");
  expect(run().gasJ).toBe(0);
  expect(batch.soupKettle.burner().panW).toBe(0);
});

test("a returning ladle parcel meets the actual raised lid and crosses an unobstructed throat", async () => {
  for (const dx of [0, 0.45]) {
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    const batch = new KitchenMealService(st, lab, "human"), transfer = props.soupTransfer;
    const kettle = props.physical(batch).find((p) => p.id === "stockpot-soup")!.mesh;
    const { mouth, lid } = stockpotOpening(kettle, "20qt");
    lid.position.x += dx;
    lid.position.y += 0.095;
    lid.traverse((node) => { node.visible = true; });
    transfer["inlet"].update();
    const kg = 0.003, edge = mouth.clone().add(new Vector3(0, 0.18, 0));
    transfer["release"](kg, edge, new Vector3());
    let age = 0;
    while (transfer.snapshot().airborneKg > 0 && age < 1) {
      age += 1 / 120;
      transfer["fall"](1 / 120);
      const r = transfer.snapshot();
      expect(r.airborneKg + r.spilledKg + r.returnedKg + r.depositedKg).toBeCloseTo(kg, 12);
    }
    const result = transfer.snapshot();
    expect(result.airborneKg).toBe(0);
    expect(result.spilledKg).toBeCloseTo(dx ? 0 : kg, 12);
    expect(result.returnedKg).toBeCloseTo(dx ? kg : 0, 12);
    expect(result.depositedKg).toBe(0);
    const centerY = edge.y - 9.80665 * age ** 2 / 2;
    if (dx) expect(centerY).toBeLessThan(mouth.y);
    else expect(centerY).toBeGreaterThan(mouth.y + 0.06);
  }
});

test("soup divided by a rim reaches the lower parked lid in the same ballistic step", async () => {
  for (const dt of [1 / 120, 0.24]) {
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    const batch = new KitchenMealService(st, lab, "human"), transfer = props.soupTransfer;
    const kettle = props.physical(batch).find((p) => p.id === "stockpot-soup")!.mesh;
    const { mouth, lid, apothem } = stockpotOpening(kettle, "20qt");
    const normal = new Vector3(Math.cos(Math.PI / 20), 0, Math.sin(Math.PI / 20));
    lid.position.addScaledVector(normal, apothem);
    lid.position.y -= 0.09;
    lid.traverse((node) => { node.visible = true; });
    transfer["inlet"].update();
    const worldNormal = kettle.localToWorld(normal).sub(kettle.getWorldPosition(new Vector3())).normalize();
    const edge = mouth.clone().addScaledVector(worldNormal, apothem);
    edge.y += 0.1;
    const kg = 0.003;
    transfer["release"](kg, edge, new Vector3());
    for (let t = 0; t < 0.24 - 1e-9; t += dt) transfer["fall"](dt);
    const sample = transfer.snapshot();
    expect(sample.returnedKg).toBeCloseTo(kg / 2, 12);
    expect(sample.spilledKg).toBeCloseTo(kg / 2, 12);
    expect(sample.airborneKg).toBe(0);
    expect(sample.depositedKg).toBe(0);
  }
});

const kettleHandleApproach = new Set(["front-kettle", "align-handles", "beside-handles", "outside-handles", "lower-outside-handles", "open-handles", "reach-kettle"]);
test("the cook's torso arrests an inward sweep of the deep stockpot ladle and lets the cook draw it clear", async () => {
  const id = "deep-stockpot-ladle", worker = "chef-prep";
  const props = await MealProps.load(st, (name) => model("meal/" + name + ".glb"));
  const batch = new KitchenMealService(st, lab, "human");
  const mesh = props.physical(batch).find(p => p.id === id)!.mesh;
  const crew = new KitchenStaffCrew(rig), at = { x: 0, y: 0, yaw: 0 };
  crew.dispatch({staff_id: worker, seq: 1, preset: "p50", at, goal: at, activity: "walk"});
  const person = crew.propose(1 / 30)[0]!, body = staffProposal(person);
  const chest = person.volumes_from.find(v => v.capsule_id === "torso_upper")!;
  const center = new Vector3(...chest.p0).lerp(new Vector3(...chest.p1), 0.5);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(staffAgentDef(worker, person.volumes_from));
  world.registerAgent(vesselAgentDef(id, [0, 0, 0], visibleSolids(mesh)));
  world.attachVessel(id, worker);
  const grasp = new GraspContacts(world);
  grasp.update(new Map(), new Map([[id, worker]]), new KitchenCadFleet());
  const rest = kitchenLocalPoseFromThreeMatrix(mesh.matrixWorld);
  const cup = mesh.getObjectByName("pour_target")!.getWorldPosition(new Vector3());
  function cupAt(x: number): RigidPose {
    return {p: [rest.p[0] + center.x - cup.x + x, rest.p[1] + center.y + cup.z, rest.p[2] + center.z - cup.y], q: rest.q};
  }
  const from = cupAt(-0.65);
  const sweep = (a: RigidPose, b: RigidPose) =>
    world.resolve([{...body, carried: {[id]: {from: a, to: b}}}]).agents.get(worker)!;
  const inward = sweep(from, cupAt(0));
  expect(inward.fraction).toBeGreaterThan(0);
  expect(inward.fraction).toBeLessThan(1);
  const strike = inward.contacts.find(c => c.a.agent === id && c.b.agent === worker && c.b.link === "torso_upper");
  expect(strike).toBeDefined();
  const closest = world.gapsBetween({agent: worker, link: "torso_upper"}, {agent: id}, .05);
  const clearance = Math.min(...closest.map(g => g.gap_m));
  expect(clearance).toBeCloseTo(strike!.gap_m, 6);
  expect(clearance).toBeGreaterThanOrEqual(-1e-6);
  expect(clearance).toBeLessThan(2 * world.skin);
  expect(sweep(inward.carried[id]!, from).fraction).toBe(1);
});

for (
  const [preset, displaced, hz = 30] of [["p50", null], ["p95", null], ["p50", null, 32], ["p95", null, 32], ["p50", "ladle"], ["p50", "kettle"],
    ["p05", null, 30], ["p05", null, 32],
    ["p50", "parked lid"], ["p50", "airborne lid"], ["p95", "low left hand", 32], ["p50", "turn with ladle"],
    ["p50", "drooping right elbow", 30], ["p95", "drooping right elbow", 30], ["p50", "obstructed pour", 30]] as const
) {
  const slidePan = displaced === "ladle" || displaced === "kettle";
  const title = displaced === "turn with ladle"
    ? "the cook turns with a full ladle and returns it clear of both forearms after serving the soup"
    : displaced === "drooping right elbow"
    ? preset + " stops stockpot-soup against forearm_R under full carrier sweep when right elbow swivel is omitted"
    : displaced === "obstructed pour"
    ? "an obstacle placed in the kettle pouring arc refuses tilt-kettle without tipping soup"
    : displaced === "low left hand"
    ? "the P95 cannot reach the kettle through the parked bean knob at its former glove height"
    : displaced === "parked lid"
    ? "the cook probes and transfers the hot soup while the removable steel lid rests on a different counter"
    : displaced === "airborne lid"
    ? "the same stockpot lid suspended in the cook's approach stops the real upper torso before probing"
    : slidePan
    ? "moving the hotel after " + displaced + " release spills the airborne soup and its heat"
    : preset + " probes, ladles, tips and reseats the 25-serving kettle in the furnished kitchen at " + hz + " Hz";
  test(title, async () => {
    const b = new KitchenMealService(st, lab, "human");
    const worker: MealWorker = {
      id: preset === "p95" ? "chef-line" : "chef-prep",
      role: "cook",
      position: [0, 0],
      atDock: () => true,
      handReady: (a) => a.id !== "probe",
    };
    for (let s = 0; s < 16000 && b.assignments.get(worker.id)?.id !== "probe"; s++) b.advance(1, [worker]);
    const a = b.assignments.get(worker.id)!;
    expect(a.id).toBe("probe");
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
    props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
    props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
    props.vegetablePour.stockEmpty();
    props.soupAdditions.stockEmpty();
    expect(b.lots.produce).toMatchObject({at:"dish-return",kg:0,holder:null});
    props.update(b);
    // This isolated hot opening bypasses the earlier cook who physically
    // returned these cans to their carriers. Keep the loaded carrier solids at
    // the two recorded raw-run transforms for the entire maneuver.
    for (const ingredient of ["base", "beans", "dry-pasta"] as const) {
      props.cargo.get(ingredient)!.visible = true;
      expect(props.physical(b).some((p) => p.id === ingredient)).toBe(true);
    }
    const opening = stockpotOpening(props.physical(b).find((p) => p.id === "stockpot-soup")!.mesh, "20qt");
    const kitchen = await model("assets/commissary_catering_3200.glb"), sh = manifest.room_shell;
    const tableName = "fx_preptable_prep_6";
    if (displaced === "parked lid" || displaced === "airborne lid") {
      props.root.attach(opening.lid);
      opening.lid.traverse((node) => { node.visible = true; });
      if (displaced === "airborne lid") {
        opening.lid.position.x -= 0.65;
      } else {
        const table = kitchen.getObjectByName(tableName)!;
        const top = new Box3().setFromObject(table, true), lid = new Box3().setFromObject(opening.lid, true);
        const span = lid.getSize(new Vector3()), middle = lid.getCenter(new Vector3());
        const x = top.max.x - span.x * .75, z = top.min.z + span.z * .75;
        kitchen.updateWorldMatrix(true,true);
        const down = new Raycaster(new Vector3(x,top.max.y+.25,z),new Vector3(0,-1,0),0,.5);
        const hit = down.intersectObject(kitchen,true)[0]!;
        expect(table.getObjectById(hit.object.id)).toBeDefined();
        opening.lid.position.add(new Vector3(x-middle.x,hit.point.y-lid.min.y,z-middle.z));
      }
      opening.lid.updateWorldMatrix(true, true);
    }
    const transfer = props.soupTransfer;
    const hotel = props.physical(b).find((p) => p.id === "soup-pan")!.mesh;
    const originalHotel = kitchenLocalPoseFromThreeMatrix(hotel.matrixWorld);
    const kettle = props.physical(b).find((p) => p.id === "stockpot-soup")!.mesh;
    const originalKettle = kitchenLocalPoseFromThreeMatrix(kettle.matrixWorld);
    const originalLadle = kitchenLocalPoseFromThreeMatrix(
      props.physical(b).find(p => p.id === "deep-stockpot-ladle")!.mesh.matrixWorld,
    );
    const contacts = new ServiceContacts(
      kitchen,
      kitchenScene.createKitchenMovers(kitchen, manifest),
      kitchenScene.addRichKitchenProps(new Scene(), sh.width_m, sh.depth_m, sh.ceiling_height_m),
      manifest.fixtures,
    );
    const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(room, "service");
    fleet.startServiceShift("human");
    const packet = fleet.snapshot(), crew = new KitchenStaffCrew(rig), d = st.soup;
    const dx = Math.cos(d.yaw), dy = Math.sin(d.yaw), dt = 1 / hz;
    const initialFood = b.soupKettle.foodKg,
      initialWater = b.soupKettle.waterKg,
      sourceC = b.soupKettle.temperatureC;
    const initialHeat = thermalJ(b);
    let last = "",
      seq = 0,
      stage = 0,
      same = 0,
      submerged = false,
      airborne = false,
      blocked = 0,
      obstacleUp = false;
    let slide = 0, moveReceiver = false, firstStrokeKg = 0, maxCarriedKg = 0;
    let kettleBlocked = 0, shelfUp = false, torsoStops = 0;
    let nearTraySamples = 0, closestTrayGapM = .10, closestCornerM = .01;
    let lowHandStops = 0, forearmStops = 0, droopGripStops = 0, pourBarUp = false, pourBarStops = 0;
    const checkedLinks = ["torso_upper", "torso_lower"];
    if (displaced === "turn with ladle") checkedLinks.push("forearm_L", "forearm_R");
    const kettleCheckedLinks = ["torso_upper", "torso_lower", "upper_arm_L", "upper_arm_R", "forearm_L", "forearm_R", "head_neck"];
    let heldKettleTicks = 0, closestKettleGapM = Infinity, closestKettlePair = "";
    let supportedReleases = 0, restingTicks = 0;
    let ladleHeldTicks = 0, ladleLoadedTicks = 0, closestLadleBodyM = Infinity, loadedTurnRad = 0;
    let previous = transfer.snapshot();
    for (let tick = 0; tick < 26000; tick++) {
      if (moveReceiver) {
        // A 0.7 m/s slide along the supporting griddle begins after release.
        slide = Math.min(0.145, slide + 0.7 * dt);
        const [x, y, z] = originalHotel.p;
        props.accept("soup-pan", {
          p: [x, y + (displaced === "kettle" ? -slide : slide), z],
          q: originalHotel.q,
        });
      }
      const plan = transfer.plan(b, a, preset)!;
      if (!shelfUp && plan.key.startsWith("soup-kettle/lift-kettle/")) {
        const top = new Vector3(0, -Infinity, 0), vertex = new Vector3();
        kettle.traverseVisible((node) => {
          if (node instanceof Mesh && !node.userData.liquid) {
            const position = node.geometry.getAttribute("position");
            for (let i = 0; i < position.count; i++) {
              vertex.fromBufferAttribute(position, i).applyMatrix4(node.matrixWorld);
              if (vertex.y > top.y) top.copy(vertex);
            }
          }
        });
        // A steel bracket 35 mm above the highest vertex on an attached rim fixture.
        contacts.world.addFixture("soup-test-overhang", [{
          shape: { kind: "box", c: [top.x, -top.z, top.y + .040], half: [.026, .026, .005] },
        }]);
        shelfUp = true;
      }
      const key = plan.key + "/" + stage, aim = plan.target.clone(), seat = plan.stancePoint;
      let x = 0, y = 0;
      for (let r = 0.36; r < 1.05; r += 0.025) {
        x = seat.x - r * dx;
        y = -seat.z - r * dy;
        if (walk.clear([x, y], [x, y])) break;
      }
      if (stage < 2) {
        aim.y += 0.14;
        if (stage === 0) {
          aim.x = x + 0.20 * dx;
          aim.z = -y - 0.20 * dy;
        }
      }
      if (key !== last) {
        const leftTarget = plan.leftTarget?.clone();
        if (displaced === "low left hand" && leftTarget && plan.key.startsWith("soup-kettle/align-handles/")) {
          // The original cold cook tried to align both hands at this height.
          leftTarget.y = 1.080000003338;
        }
        const loaded = plan.held ? transfer.loadFor(worker.id) : null;
        if (loaded?.size_m && plan.leftTarget) {
          maxCarriedKg = Math.max(maxCarriedKg, loaded.kg);
          expect(loaded.centre.y).toBeGreaterThan(.85);
        }
        crew.dispatch({
          staff_id: worker.id,
          preset,
          seq: ++seq,
          ...(seq === 1 ? { at: { x: x - 0.70 * dx, y: y - 0.70 * dy, yaw: d.yaw } } : {}),
          goal: { x, y, yaw: d.yaw },
          walk_facing_rad: displaced === "turn with ladle" && ["cross", "back-range"].includes(plan.key.split("/")[2]!)
            ? undefined : d.yaw,
          activity: "prep",
          carry_hand: plan.held && !plan.leftTarget ? "right" : "both",
          preserve_work_grip: plan.preserveGripDuringWalk,
          torso_yaw_rad: plan.torsoYawRad,
          right_elbow_swivel_rad: displaced === "drooping right elbow" ? undefined : plan.rightElbowSwivelRad,
          load: loaded?.size_m
            ? {
              id: plan.toolId,
              mass_kg: loaded.kg,
              size_m: loaded.size_m,
              center_m: [loaded.centre.x, -loaded.centre.z, loaded.centre.y],
            }
            : undefined,
          free_hand: "tuck",
          gesture: plan.gesture,
          work_point: { x: aim.x, y: -aim.z, z: aim.y },
          left_work_point: leftTarget
            ? { x: leftTarget.x, y: -leftTarget.z, z: leftTarget.y }
            : undefined,
          left_pinch: Boolean(plan.leftPinch && leftTarget),
          grip_frame: plan.gripFrame
            ? (displaced === "drooping right elbow" && plan.rightElbowSwivelRad !== undefined && plan.gripFrame.held
              ? { ...plan.gripFrame, held: { ...plan.gripFrame.held, pot: undefined } }
              : plan.gripFrame)
            : undefined,
        });
        same = 0;
        last = key;
      }
      const motions = crew.propose(dt);
      contacts.resolve(
        cad,
        packet,
        packet,
        motions,
        () => {},
        props.physical(b, motions),
        new Map([[worker.id, plan.toolId]]),
        dt,
        [],
      );
      const result = contacts.last!.agents.get(worker.id)!;
      const carried = result.carried[plan.toolId];
      if (carried) props.accept(plan.toolId, carried);
      crew.commitFraction(worker.id, result.fraction);
      const frame = crew.frames()[0]!, hand = frame.sockets.pinch_grip_R;
      if (displaced === "obstructed pour" && !pourBarUp && plan.key.startsWith("soup-kettle/tilt-kettle/")) {
        const panPos = hotel.getWorldPosition(new Vector3());
        contacts.world.addFixture("soup-test-pour-bar", [{
          shape: {
            kind: "box",
            half: [0.22, 0.22, 0.02],
            c: [panPos.x + 0.03, -(panPos.z + 0.035), panPos.y + 0.62],
          },
        }]);
        pourBarUp = true;
      }
      if (!displaced && result.carried["stockpot-soup"]) {
        heldKettleTicks++;
        expect(frame.audit.rom_violations).toEqual([]);
        expect(frame.audit.com_inside_support).toBe(true);
        for (const link of kettleCheckedLinks) {
          const gaps = contacts.world.gapsBetween({agent: worker.id, link}, {agent: "stockpot-soup"}, 1.5);
          expect(gaps.length).toBeGreaterThan(0);
          for (const g of gaps) {
            if (g.gap_m < closestKettleGapM) {
              closestKettleGapM = g.gap_m;
              closestKettlePair = `${link}/shape${g.a.shape}<->stockpot-soup/body/shape${g.b.shape}@${plan.key}`;
            }
            expect(g.gap_m).toBeGreaterThan(-1e-6);
          }
        }
      }
      if (result.carried["deep-stockpot-ladle"]) {
        ladleHeldTicks++;
        if (previous.carriedKg > 0) {
          ladleLoadedTicks++;
          loadedTurnRad = Math.max(loadedTurnRad, Math.acos(Math.cos(frame.root.yaw - d.yaw)));
        }
        for (const link of checkedLinks) {
          const gaps = contacts.world.gapsBetween({agent: worker.id, link}, {agent: "deep-stockpot-ladle"}, 1.5);
          expect(gaps.length).toBeGreaterThan(0);
          for (const g of gaps) closestLadleBodyM = Math.min(closestLadleBodyM, g.gap_m);
        }
      }
      if (!displaced && plan.leftTarget && kettleHandleApproach.has(plan.key.split("/")[1]!)) {
        const nearby = contacts.world.gapsBetween({agent: worker.id}, {fixture: "vessel:beans"}, .10);
        if (nearby.length) ++nearTraySamples;
        for (const pair of nearby) closestTrayGapM = Math.min(closestTrayGapM, pair.gap_m);
      }
      const realHand = new Vector3(hand[0], hand[2], -hand[1]);
      if (stage < 2 && realHand.distanceTo(aim) < 0.065) stage++;
      const kettleSupported = contacts.supportsResting("stockpot-soup", st.soup.fixture);
      const bilateralKettleGrip = Boolean(contacts.grasp.stockpotGrips(worker.id));
      const r = transfer.observe(b, a, frame, dt, kettleSupported, bilateralKettleGrip)!;
      if (!displaced && (bilateralKettleGrip || plan.key.startsWith("soup-kettle/reach-kettle/"))) {
        // Only the straight bar of each handle gives under the pads. At a corner of the loop the same thumb is stopped.
        const bars = [...contacts.grasp.handleOf("stockpot-soup", "staff"), ...contacts.grasp.handleOfLeft("stockpot-soup")];
        expect(bars.length).toBe(2);
        for (const link of ["thumb_02_R", "thumb_03_R", "index_02_R", "index_03_R", "thumb_02_L", "thumb_03_L", "index_02_L", "index_03_L"]) {
          for (const g of contacts.world.gapsBetween({agent: worker.id, link}, {agent: "stockpot-soup"}, .01)) {
            if (!bars.includes(g.b.shape)) closestCornerM = Math.min(closestCornerM, g.gap_m);
          }
        }
      }
      if (!displaced && plan.key.startsWith("soup-kettle/reseat-kettle/")) {
        // The last loaded pose must already bear on the grate before the hands let go.
        expect(plan.held).toBe(true);
        expect(carried).toBeDefined();
        if (!transfer.loadFor(worker.id)) {
          expect(contacts.supportsPlacement("stockpot-soup", worker.id, st.soup.fixture)).toBe(true);
          expect(r.kettleOnRing).toBe(true);
          supportedReleases++;
        }
      }
      if (!displaced && plan.key.startsWith("soup-kettle/release-kettle/")) {
        expect(plan.held).toBe(false);
        expect(transfer.loadFor(worker.id)).toBeNull();
        expect(kettleSupported).toBe(true);
        restingTicks++;
      }
      if (displaced === "drooping right elbow" && plan.key.startsWith("soup-kettle/tilt-kettle/")) {
        const hit = result.contacts.find(c =>
          c.a.agent === "stockpot-soup" && c.b.agent === worker.id && c.b.link === "forearm_R");
        if (hit && result.fraction < .001) {
          expect(hit.gap_m).toBeGreaterThan(-1e-6);
          expect(hit.gap_m).toBeLessThan(contacts.world.skin);
          if (++forearmStops === 16) break;
        } else forearmStops = 0;
        if (r.kettleLostGripSteps > 0 && result.fraction < .001) {
          if (++droopGripStops === 16) break;
        } else droopGripStops = 0;
      }
      if (displaced === "obstructed pour" && pourBarUp && plan.key.startsWith("soup-kettle/tilt-kettle/")) {
        const hit = result.contacts.find(c => c.a.agent === "stockpot-soup" && c.b.fixture === "soup-test-pour-bar");
        if (hit && result.fraction < .001) {
          expect(r.tippedKg).toBe(0);
          expect(r.complete).toBe(false);
          if (++pourBarStops === 16) break;
        } else pourBarStops = 0;
      }
      if (displaced === "low left hand" && plan.key.startsWith("soup-kettle/align-handles/")) {
        const knob = contacts.grasp.handleOf("beans", "staff");
        const strike = result.contacts.find(c => (c.a.link === "pinky_01_L" || c.a.link === "pinky_02_L") &&
          c.b.fixture === "vessel:beans" && knob.includes(c.b.shape));
        if (strike && result.fraction < .001) {
          expect(strike.gap_m).toBeGreaterThan(0);
          expect(strike.gap_m).toBeLessThan(contacts.world.skin);
          if (++lowHandStops === 16) break;
        } else lowHandStops = 0;
      }
      if (displaced === "parked lid" && (tick === 0 || r.complete)) {
        const support=contacts.world.restingSupport("stockpot-soup-lid",kitchenLocalPoseFromThreeMatrix(opening.lid.matrixWorld),tableName,.002,.95);
        expect(support).not.toBeNull();
        expect(Math.abs(support!.gap_m)).toBeLessThan(1e-5);
      }
      if (displaced === "airborne lid") {
        const hit=result.contacts.find(c=>c.a.agent===worker.id&&c.a.link==="torso_upper"&&c.b.agent==="stockpot-soup-lid");
        if (hit && result.fraction < .001) {
          expect(hit.gap_m).toBeGreaterThan(-1e-6);
          expect(hit.gap_m).toBeLessThan(.00151);
          if (++torsoStops === 30) break;
        } else torsoStops=0;
      }
      if (
        shelfUp && kettleBlocked < 5 && result.fraction < .001 &&
        result.contacts.some((c) => c.a.agent === "stockpot-soup" && c.b.fixture === "soup-test-overhang")
      ) {
        expect(r.kettleOnRing).toBe(false);
        expect(r.tippedKg).toBe(0);
        expect(r.complete).toBe(false);
        if (++kettleBlocked === 5) contacts.world.removeFixture("soup-test-overhang");
      }
      expect(b.receiveSoupLadle(worker.id, r)).toBe(true);
      if (r.phase === "right" && firstStrokeKg === 0) firstStrokeKg = r.scoopedKg;
      expect(r.tippedKg).toBeCloseTo(r.tippedDepositedKg + r.tippedSpilledKg + r.tippedAirborneKg, 9);
      expect(r.scoopedKg).toBeCloseTo(
        r.returnedKg + r.spilledKg + r.depositedKg + r.carriedKg + r.airborneKg,
        9,
      );
      // A second poll of one accepted frame cannot credit another sample or another scoop.
      expect(transfer.observe(b, a, frame, dt, kettleSupported, bilateralKettleGrip)).toEqual(r);
      submerged ||= r.tipImmersionM >= 0.012;
      airborne ||= r.airborneKg > 0;
      if (
        displaced === "ladle" && r.carriedKg < 1e-8 && r.airborneKg > 0.001 ||
        displaced === "kettle" && r.tippedAirborneKg > .001
      ) moveReceiver = true;
      if (!obstacleUp && r.phase === "dip") {
        // Insert a removable steel guard across the clear stockpot mouth from above.
        const center = opening.mouth;
        contacts.world.addFixture("soup-test-lid", [{
          shape: {
            kind: "cylinder",
            rTop: 0.155,
            rBottom: 0.155,
            halfHeight: 0.003,
            c: [center.x, -center.z, center.y + 0.005],
          },
        }]);
        obstacleUp = true;
      }
      if (
        obstacleUp && blocked < 5 && result.fraction < 0.001 &&
        result.contacts.some((c) => c.b.fixture === "soup-test-lid")
      ) {
        expect(r.scoopedKg).toBe(0);
        expect(r.probeC).toBe(null);
        if (++blocked === 5) contacts.world.removeFixture("soup-test-lid");
      }
      if (
        r.phase !== previous.phase || r.scoopedKg !== previous.scoopedKg ||
        r.depositedKg !== previous.depositedKg
      ) same = 0;
      previous = r;
      if (++same > 300) {
        throw new Error(
          JSON.stringify({
            preset,
            key,
            root: frame.root,
            gap: aim.distanceTo(realHand),
            target: aim.toArray(),
            contacts: result.contacts.slice(0, 2),
            r,
          }),
        );
      }
      if (
        displaced === "kettle"
          ? r.tippedSpilledKg > .001
          : slidePan
          ? moveReceiver && !r.airborneKg
          : r.complete
      ) break;
    }
    const r = transfer.snapshot();
    if (!displaced) {
      expect(heldKettleTicks).toBeGreaterThan(100);
      expect(supportedReleases).toBe(1);
      expect(restingTicks).toBeGreaterThan(0);
    }
    if (!displaced || displaced === "turn with ladle") {
      expect(ladleHeldTicks).toBeGreaterThan(ladleLoadedTicks);
      expect(ladleLoadedTicks).toBeGreaterThan(0);
      expect(closestLadleBodyM).toBeGreaterThanOrEqual(-1e-6);
      const parked = props.physical(b).find(p => p.id === "deep-stockpot-ladle")!;
      expect(parked.holder).toBeNull();
      const returned = kitchenLocalPoseFromThreeMatrix(parked.mesh.matrixWorld);
      expect(Math.hypot(...returned.p.map((v, i) => v - originalLadle.p[i]!))).toBeLessThan(0.006);
      if (displaced === "turn with ladle") {
        expect(loadedTurnRad).toBeGreaterThan(1.4);
        expect(r.spilledKg).toBe(0);
      }
    }
    if (displaced === "drooping right elbow") {
      if (preset === "p50") {
        expect(forearmStops).toBe(16);
        expect(r.peakKettleTiltRad).toBeLessThan(1.45);
      } else {
        expect(droopGripStops).toBe(16);
        expect(r.kettleLostGripSteps).toBeGreaterThan(0);
        expect(r.peakKettleTiltRad).toBeLessThan(0.85);
        expect(r.tippedKg).toBe(0);
      }
      expect(r.complete).toBe(false);
      return;
    }
    if (displaced === "obstructed pour") {
      expect(pourBarStops).toBe(16);
      expect(r.tippedKg).toBe(0);
      expect(r.complete).toBe(false);
      return;
    }
    if (displaced === "low left hand") {
      expect(lowHandStops).toBe(16);
      expect(r.depositedKg).toBeGreaterThan(1.6);
      expect(r.kettleGripSamples).toBe(0);
      expect(r.tippedKg).toBe(0);
      expect(r.kettleOnRing).toBe(true);
      expect(r.complete).toBe(false);
      return;
    }
    if (displaced === "airborne lid") {
      expect(torsoStops).toBe(30);
      expect(r.probeC).toBeNull();
      expect(r.scoopedKg).toBe(0);
      expect(r.depositedKg).toBe(0);
      expect(r.complete).toBe(false);
      return;
    }
    if (slidePan) {
      expect(slide).toBeGreaterThan(0.04);
      expect(r.spilledKg).toBeGreaterThan(0.001);
      expect(b.spilledSoupHeatJ).toBeGreaterThan(0);
      expect(r.complete).toBe(false);
      if (displaced === "ladle") {
        expect(r.scoopedKg).toBeGreaterThan(.20);
        expect(r.scoopedKg).toBeLessThan(.237);
      } else {
        expect(r.tippedSpilledKg).toBeGreaterThan(.001);
        expect(r.tippedKg).toBeCloseTo(r.tippedAirborneKg + r.tippedDepositedKg + r.tippedSpilledKg, 9);
      }
    } else {
      expect(r.complete).toBe(true);
      if (!displaced) {
        expect(nearTraySamples).toBeGreaterThan(0);
        expect(closestTrayGapM).toBeGreaterThan(.005);
        expect(closestKettleGapM, closestKettlePair).toBeGreaterThan(.008);
        expect(closestKettlePair).toContain("stockpot-soup");
      }
      expect(firstStrokeKg).toBeGreaterThan(.20);
      expect(firstStrokeKg).toBeLessThan(.237);
      expect(r.tippedDepositedKg).toBeGreaterThan(3.5);
      expect(r.remainingKg).toBeGreaterThan(0);
      expect(r.remainingKg).toBeLessThan(.060);
      expect(r.heelBottomClearanceM!).toBeLessThan(.012);
      expect(r.strokes).toBeGreaterThanOrEqual(7);
      expect(r.kettleGripSamples).toBeGreaterThan(100);
      expect(r.kettleBilateralGripSamples).toBe(r.kettleGripSamples);
      // Half a millimetre to spare: a stance off by a tenth of one must not decide whether the hand closes.
      expect(closestCornerM).toBeGreaterThan(contacts.world.skin + .0005);
      expect(r.kettleLostGripSteps).toBe(0);
      expect(contacts.grasp.faults().filter((a) => a.enforced || a.prop === "stockpot-soup")).toHaveLength(0);
      expect(r.peakKettleGripErrorM).toBeLessThan(.022);
      expect(r.peakKettleTiltRad).toBeGreaterThan(1.53);
      expect(maxCarriedKg).toBeGreaterThan(6.85);
      expect(kettleBlocked).toBe(5);
      expect(transfer.controlsKettle).toBe(false);
      expect(r.kettleOnRing).toBe(true);
      const returned = kitchenLocalPoseFromThreeMatrix(kettle.matrixWorld);
      expect(Math.hypot(...returned.p.map((v, i) => v - originalKettle.p[i]!))).toBeLessThan(.006);
      expect(Math.abs(returned.q.reduce((s, v, i) => s + v * originalKettle.q[i]!, 0))).toBeGreaterThan(
        .9999,
      );
      const returnedSupport = contacts.world.restingSupport("stockpot-soup", returned, "fx_range_6b_1", .002, .88);
      expect(returnedSupport).not.toBeNull();
      expect(returnedSupport!.b.fixture).toBe("fx_range_6b_1");
      expect(returnedSupport!.normal[2]).toBeGreaterThan(.99);
      expect(returnedSupport!.gap_m).toBeGreaterThan(-1e-6);
      expect(returnedSupport!.gap_m).toBeLessThanOrEqual(.002);
      expect(r.spilledKg).toBe(0);
    }
    expect(blocked).toBe(5);
    expect(submerged && airborne).toBe(true);
    expect(r.probeC!).toBeGreaterThanOrEqual((165 - 32) * 5 / 9);
    expect(r.probeC!).toBeLessThanOrEqual(sourceC);
    expect(r.depositedKg + r.spilledKg + r.airborneKg + r.carriedKg + r.returnedKg).toBeCloseTo(
      r.scoopedKg,
      9,
    );
    if (displaced !== "kettle") expect(r.returnedKg + r.airborneKg + r.carriedKg).toBeLessThan(1e-8);
    const foodFraction = initialFood / (initialFood + initialWater);
    expect(b.soupHotel.foodKg + b.soupKettle.foodKg + b.soupInFlight.foodKg + r.spilledKg * foodFraction)
      .toBeCloseTo(initialFood, 9);
    expect(
      b.soupHotel.waterKg + b.soupKettle.waterKg + b.soupInFlight.waterKg + r.spilledKg * (1 - foodFraction),
    ).toBeCloseTo(
      initialWater,
      9,
    );
    expect(b.soupHotel.temperatureC).toBeGreaterThan(22);
    expect(b.soupHotel.temperatureC).toBeLessThan(sourceC);
    expect(thermalJ(b) + b.spilledSoupHeatJ).toBeCloseTo(initialHeat, 7);
  }, 120000);
}

test("the soup stockpot seats on the physical range grate at start and refuses onRing when hovering or without the grate", async () => {
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const b = new KitchenMealService(st, lab, "human");
  const kitchen = await model("assets/commissary_catering_3200.glb"), sh = manifest.room_shell;
  const contacts = new ServiceContacts(
    kitchen,
    kitchenScene.createKitchenMovers(kitchen, manifest),
    kitchenScene.addRichKitchenProps(new Scene(), sh.width_m, sh.depth_m, sh.ceiling_height_m),
    manifest.fixtures,
  );
  const cookware = props.physical(b);
  const kettleMesh = cookware.find((p) => p.id === "stockpot-soup")!.mesh;
  const originalKettle = kitchenLocalPoseFromThreeMatrix(kettleMesh.matrixWorld);
  const pastaPot = cookware.find((p) => p.id === "stockpot-pasta")!.mesh;
  const pastaPose = kitchenLocalPoseFromThreeMatrix(pastaPot.matrixWorld);

  const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(room, "service");
  fleet.startServiceShift("human");
  const packet = fleet.snapshot();
  contacts.resolve(cad, packet, packet, [], () => {}, cookware, new Map(), 1 / 30, []);

  for (const [id, pose, dock, grate] of [
    ["stockpot-soup", originalKettle, st.soup, "fx_range_6b_1"],
    ["stockpot-pasta", pastaPose, st.pasta, "fx_range_6b_2"],
  ] as const) {
    expect(pose.p[2]).toBeCloseTo(dock.work[2], 6);
    const support = contacts.world.restingSupport(id, pose, grate, .002, .88);
    expect(support).not.toBeNull();
    expect(support!.b.fixture).toBe(grate);
    expect(support!.normal[2]).toBeGreaterThan(.99);
    expect(support!.gap_m).toBeGreaterThan(-1e-6);
    expect(support!.gap_m).toBeLessThan(.0005);
  }

  const transfer = props.soupTransfer, kettle = transfer["finish"].kettle;
  transfer.setKettleSupport(contacts.supportsResting("stockpot-soup", st.soup.fixture));
  expect(kettle.onRing).toBe(true);

  // Hovering at the former +4 mm dock height (0.918 m) or +2.5 mm has no upward steel support and must not count as onRing.
  for (const hoverM of [.004, .0025]) {
    const [x, y, z] = pastaPose.p;
    const raised: RigidPose = { ...pastaPose, p: [x, y, z + hoverM] };
    expect(contacts.world.restingSupport("stockpot-pasta", raised, "fx_range_6b_2", .002, .88)).toBeNull();
    const hovering = kettle.translated(new Vector3(0, hoverM, 0));
    kettle.accept(hovering);
    expect(contacts.world.restingSupport("stockpot-soup", hovering, "fx_range_6b_1", .002, .88)).toBeNull();
    transfer.setKettleSupport(false);
    expect(kettle.onRing).toBe(false);
    // Even without an explicit physical override, StockpotFinish.onRing rejects hovering above the physical dock plane.
    transfer.setKettleSupport(null);
    expect(kettle.onRing).toBe(false);
  }

  // 100 mm vertical lift and swept return back onto the physical range grate with the rim hardware mounted.
  kettle.accept(originalKettle);
  kettle.mount();
  const lifted = kettle.translated(new Vector3(0, .10, 0));
  contacts.world.removeFixture("vessel:stockpot-soup");
  contacts.world.removeFixture("vessel:soup-tipping-rest");
  contacts.world.removeFixture("vessel:soup-addition-tipping-rest");
  contacts.world.registerAgent({ id: "stockpot-soup-cycle", kind: "vessel", links: [{ id: "body", shapes: visibleSolids(kettleMesh) }] });
  contacts.world.setAgentPose("stockpot-soup-cycle", originalKettle);
  const upMove = contacts.world.resolve([{ id: "stockpot-soup-cycle", root: { from: originalKettle, to: lifted }, links: {} }]).agents.get("stockpot-soup-cycle")!;
  expect(upMove.fraction).toBe(1);
  kettle.accept(upMove.root);
  expect(contacts.world.restingSupport("stockpot-soup-cycle", upMove.root, "fx_range_6b_1", .002, .88)).toBeNull();
  transfer.setKettleSupport(false);
  expect(kettle.onRing).toBe(false);

  const downMove = contacts.world.resolve([{ id: "stockpot-soup-cycle", root: { from: upMove.root, to: originalKettle }, links: {} }]).agents.get("stockpot-soup-cycle")!;
  expect(downMove.fraction).toBeLessThan(1);
  expect(downMove.contacts.some(c => c.b.fixture === "fx_range_6b_1" && c.normal[2] > .99)).toBe(true);
  kettle.accept(downMove.root);
  const landedSupport = contacts.world.restingSupport("stockpot-soup-cycle", downMove.root, "fx_range_6b_1", .002, .88);
  expect(landedSupport).not.toBeNull();
  expect(landedSupport!.b.fixture).toBe("fx_range_6b_1");
  expect(landedSupport!.normal[2]).toBeGreaterThan(.99);
  expect(landedSupport!.gap_m).toBeGreaterThan(-1e-6);
  expect(landedSupport!.gap_m).toBeLessThanOrEqual(.002);
  transfer.setKettleSupport(true);
  expect(kettle.onRing).toBe(true);
  contacts.world.removeAgent("stockpot-soup-cycle");
  kettle.release();

  // Negative control: removing the physical range grate refuses onRing even at the nominal dock coordinates.
  kettle.accept(originalKettle);
  contacts.world.detachVessel("stockpot-soup", originalKettle);
  contacts.resolve(cad, packet, packet, [], () => {}, props.physical(b), new Map(), 1 / 30, []);
  expect(contacts.supportsResting("stockpot-soup", st.soup.fixture)).toBe(true);
  contacts.world.removeFixture("fx_range_6b_1");
  expect(contacts.supportsResting("stockpot-soup", st.soup.fixture)).toBe(false);
  expect(contacts.supportsResting("stockpot-pasta", st.pasta.fixture)).toBe(true);
  contacts.world.removeFixture("fx_range_6b_2");
  expect(contacts.supportsResting("stockpot-pasta", st.pasta.fixture)).toBe(false);
  transfer.setKettleSupport(contacts.supportsResting("stockpot-soup", st.soup.fixture));
  expect(kettle.onRing).toBe(false);
});

test("full carrier sweep arrests the open-loop stockpot against a drooping forearm_R before 0.85 rad for P50 and P95", async () => {
  for (const preset of ["p50", "p95"] as const) {
    const wid = preset === "p95" ? "chef-line" : "chef-prep";
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    const b = new KitchenMealService(st, lab, "human");
    props.vegetablePour.stockEmpty();
    props.soupAdditions.stockEmpty();
    props.update(b);
    const finish = props.soupTransfer["finish"], kettle = finish.kettle;
    finish["task"] = "reach-kettle";
    finish.plan(preset);
    kettle.mount();
    const lip = finish["pan"].getWorldPosition(new Vector3()).add(new Vector3(.029, preset === "p50" ? .493 : .56, .035));
    const startPose = kettle.over(lip, -0.20, -1);
    const tiltedPose = kettle.over(lip, -0.82, -1);
    const hTilted = kettle.hands(tiltedPose);
    const at = { x: 14.11, y: -(hTilted.target.z + hTilted.leftTarget.z) / 2 - (preset === "p50" ? .13 : .04), yaw: 0 };
    const crew = new KitchenStaffCrew(rig);
    crew.dispatch({
      staff_id: wid,
      preset,
      seq: 1,
      at,
      goal: at,
      activity: "prep",
      gesture: "touch",
      carry_hand: "both",
      free_hand: "tuck",
      work_point: { x: hTilted.target.x, y: -hTilted.target.z, z: hTilted.target.y },
      left_work_point: { x: hTilted.leftTarget.x, y: -hTilted.leftTarget.z, z: hTilted.leftTarget.y },
      left_pinch: true,
    });
    for (let k = 0; k < 4; k++) crew.step(0.25);
    const person = crew.propose(0)[0]!;
    // Keep only non-hand body/arm capsules for the drooping cook so the sweep isolates forearm_R vs stockpot-soup.
    const armVolumes = person.volumes_from.filter((v) => !/thumb|index|middle|ring|pinky|hand_/.test(v.capsule_id));
    const world = new SpatialContactWorld({ skin_m: .0015, slideIterations: 0 });
    world.registerAgent(staffAgentDef(wid, armVolumes));
    world.registerAgent(vesselAgentDef("stockpot-soup", [0, 0, 0], visibleSolids(kettle.pot)));
    const grasp = new GraspContacts(world, SERVICE_GRASP);
    grasp.measure("stockpot-soup", kettle.pot);
    world.attachVessel("stockpot-soup", wid);
    grasp.update(new Map(), new Map([["stockpot-soup", wid]]), new KitchenCadFleet());
    const body = staffProposal({ ...person, volumes_from: armVolumes, volumes_to: armVolumes });
    const res = world.resolve([{ ...body, carried: { "stockpot-soup": { from: startPose, to: tiltedPose } } }]).agents.get(wid)!;
    expect(res.fraction).toBeGreaterThan(0);
    expect(res.fraction).toBeLessThan(1);
    const hit = res.contacts.find((c) => c.a.agent === "stockpot-soup" && c.b.agent === wid && c.b.link === "forearm_R");
    expect(hit).toBeDefined();
    expect(hit!.gap_m).toBeGreaterThan(-1e-6);
    expect(hit!.gap_m).toBeLessThan(2 * world.skin);
    kettle.release();
  }
});

test("unverified or lost bilateral crossbar contact refuses stockpot-soup mount, lift, and held motion", async () => {
  const kitchen = await model("assets/commissary_catering_3200.glb"), sh = manifest.room_shell;
  const makeEnv = async (stripManifestSockets: boolean) => {
    const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
    const b = new KitchenMealService(st, lab, "human");
    props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
    props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
    props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
    props.vegetablePour.stockEmpty();
    props.soupAdditions.stockEmpty();
    props.update(b);
    const potMesh = props.physical(b).find((p) => p.id === "stockpot-soup")!.mesh;
    if (stripManifestSockets) {
      for (const name of ["stockpot_manifest_grip_L", "stockpot_manifest_grip_R"]) {
        const marker = potMesh.getObjectByName(name);
        if (marker?.parent) marker.parent.remove(marker);
      }
    }
    const contacts = new ServiceContacts(
      kitchen,
      kitchenScene.createKitchenMovers(kitchen, manifest),
      kitchenScene.addRichKitchenProps(new Scene(), sh.width_m, sh.depth_m, sh.ceiling_height_m),
      manifest.fixtures,
    );
    const cad = new KitchenCadFleet(), fleet = new CommissaryFleetController(room, "service");
    fleet.startServiceShift("human");
    const packet = fleet.snapshot();
    contacts.resolve(cad, packet, packet, [], () => {}, props.physical(b, []), new Map(), 1 / 30, []);
    return { props, b, contacts, cad, packet, potMesh };
  };

  // (1) Planted negative: stripping manifest crossbar grip sockets removes enforced crossbar handles
  //     and refuses any legacy whole-hand exemption on stockpot-soup.
  const stripped = await makeEnv(true);
  expect(stripped.contacts.grasp.handleOf("stockpot-soup", "staff")).toEqual([]);
  expect(stripped.contacts.grasp.handleOfLeft("stockpot-soup")).toEqual([]);
  const potPose = kitchenLocalPoseFromThreeMatrix(stripped.potMesh.matrixWorld);
  const root = { x: 14.05747, y: 8.14973, yaw: 0 };
  const seatL = { x: potPose.p[0] - 0.01481, y: potPose.p[1] + 0.18185, z: potPose.p[2] + 0.20654 };
  const seatR = { x: potPose.p[0] - 0.01481, y: potPose.p[1] - 0.18265, z: potPose.p[2] + 0.21000 };
  const crewStripped = new KitchenStaffCrew(rig);
  crewStripped.dispatch({
    staff_id: "chef-prep",
    preset: "p50",
    seq: 1,
    at: root,
    goal: root,
    activity: "prep",
    gesture: "touch",
    left_pinch: true,
    work_point: seatR,
    left_work_point: seatL,
    grip_frame: {
      L: { wrist_flex_rad: 0.85, elbow_swivel_rad: 0, finger_flex: [0, 0] },
      R: { wrist_flex_rad: 0.85, elbow_swivel_rad: -0.3, finger_flex: [0, 0] },
    },
  });
  for (let k = 0; k < 4; k++) crewStripped.step(0.25);
  crewStripped.dispatch({
    staff_id: "chef-prep",
    preset: "p50",
    seq: 2,
    at: root,
    goal: root,
    activity: "prep",
    gesture: "touch",
    left_pinch: true,
    work_point: seatR,
    left_work_point: seatL,
    grip_frame: {
      L: { wrist_flex_rad: 0.85, elbow_swivel_rad: 0, finger_flex: [0.65, 0.57] },
      R: { wrist_flex_rad: 0.85, elbow_swivel_rad: -0.3, finger_flex: [0.60, 0.56] },
    },
  });
  const mStripped = crewStripped.propose(0.25);
  stripped.contacts.resolve(
    stripped.cad,
    stripped.packet,
    stripped.packet,
    mStripped,
    () => {},
    stripped.props.physical(stripped.b, mStripped),
    new Map([["chef-prep", "stockpot-soup"]]),
    0.25,
    [],
  );
  // Without manifest crossbar handles, closing onto the crossbar is physically blocked (no LEGACY_HAND exemption).
  expect(stripped.contacts.last!.agents.get("chef-prep")!.fraction).toBeLessThan(1);
  expect(stripped.contacts.grasp.stockpotGrips("chef-prep")).toBeNull();

  // (2) Planted negative: open digits at exact seated handle coordinates (< 5 mm socket distance)
  //     cannot mount or lift the kettle; then verified bilateral crossbar grip admits mount and
  //     subsequent grip loss freezes held kettle motion.
  const env = await makeEnv(false);
  expect(env.contacts.grasp.handleOf("stockpot-soup", "staff").length).toBeGreaterThan(0);
  expect(env.contacts.grasp.handleOfLeft("stockpot-soup").length).toBeGreaterThan(0);
  const finish = env.props.soupTransfer["finish"];
  // Position finish at reach-kettle directly with the kettle seated on the range grate.
  finish["task"] = "reach-kettle";
  finish.plan("p50");
  const crew = new KitchenStaffCrew(rig);
  crew.dispatch({
    staff_id: "chef-prep",
    preset: "p50",
    seq: 1,
    at: root,
    goal: root,
    activity: "prep",
    gesture: "touch",
    left_pinch: true,
    work_point: seatR,
    left_work_point: seatL,
    grip_frame: {
      L: { wrist_flex_rad: 0.85, elbow_swivel_rad: 0, finger_flex: [0, 0] },
      R: { wrist_flex_rad: 0.85, elbow_swivel_rad: -0.3, finger_flex: [0, 0] },
    },
  });
  for (let k = 0; k < 4; k++) crew.step(0.25);
  const mOpen = crew.propose(1 / 30);
  env.contacts.resolve(
    env.cad,
    env.packet,
    env.packet,
    mOpen,
    () => {},
    env.props.physical(env.b, mOpen),
    new Map([["chef-prep", "stockpot-soup"]]),
    1 / 30,
    [],
  );
  crew.commitFraction("chef-prep", env.contacts.last!.agents.get("chef-prep")!.fraction);
  const fOpen = crew.frames()[0]!;
  expect(finish.kettle.gripError(fOpen, undefined, true)).toBeLessThan(0.005);
  expect(env.contacts.grasp.stockpotGrips("chef-prep")).toBeNull();
  for (let i = 0; i < 20; i++) {
    finish.update(fOpen, 3.68, 1 / 30, 0, true, false);
  }
  expect(finish.kettle.assembly).toBe(false);
  expect(finish.motion.kettleGripSamples).toBe(0);
  expect(finish.motion.kettleBilateralGripSamples).toBe(0);
  expect(finish.kettle.onRing).toBe(true);
  expect(finish.complete).toBe(false);

  // Now close onto both manifest crossbars: bilateral opposed witness admits mount and lift.
  crew.dispatch({
    staff_id: "chef-prep",
    preset: "p50",
    seq: 2,
    at: root,
    goal: root,
    activity: "prep",
    gesture: "touch",
    left_pinch: true,
    work_point: seatR,
    left_work_point: seatL,
    grip_frame: {
      L: { wrist_flex_rad: 0.85, elbow_swivel_rad: 0, finger_flex: [0.65, 0.57] },
      R: { wrist_flex_rad: 0.85, elbow_swivel_rad: -0.3, finger_flex: [0.60, 0.56] },
    },
  });
  for (let i = 0; i < 20; i++) {
    const m = crew.propose(1 / 30);
    env.contacts.resolve(
      env.cad,
      env.packet,
      env.packet,
      m,
      () => {},
      env.props.physical(env.b, m),
      new Map([["chef-prep", "stockpot-soup"]]),
      1 / 30,
      [],
    );
    crew.commitFraction("chef-prep", env.contacts.last!.agents.get("chef-prep")!.fraction);
  }
  const fClosed = crew.frames()[0]!;
  const witness = env.contacts.grasp.stockpotGrips("chef-prep");
  expect(witness).not.toBeNull();
  for (const side of [witness!.left, witness!.right]) {
    const dot = side.index.normal[0] * side.thumb.normal[0] +
      side.index.normal[1] * side.thumb.normal[1] +
      side.index.normal[2] * side.thumb.normal[2];
    expect(dot).toBeLessThan(-0.5);
    expect(side.index.gap_m).toBeGreaterThanOrEqual(-0.002001);
    expect(side.thumb.gap_m).toBeGreaterThanOrEqual(-0.002001);
  }
  for (let i = 0; i < 6; i++) {
    finish.update(fClosed, 3.68, 1 / 30, 0, true, true);
  }
  expect(finish.kettle.assembly).toBe(true);
  expect(finish.plan("p50").key).toStartWith("soup-kettle/lift-kettle/");

  // Losing bilateral grip mid-carry increments kettleLostGripSteps and freezes held kettle motion.
  const beforePose = finish.kettle.pose();
  finish.update(fClosed, 3.68, 1 / 30, 0, false, false);
  expect(finish.motion.kettleLostGripSteps).toBe(1);
  const liftedProposal = crew.propose(1 / 30);
  const movedProposal = liftedProposal.map((p) => ({
    ...p,
    sockets_to: {
      ...p.sockets_to,
      pinch_grip_L: [p.sockets_to.pinch_grip_L[0], p.sockets_to.pinch_grip_L[1], p.sockets_to.pinch_grip_L[2] + 0.08] as [number, number, number],
      pinch_grip_R: [p.sockets_to.pinch_grip_R[0], p.sockets_to.pinch_grip_R[1], p.sockets_to.pinch_grip_R[2] + 0.08] as [number, number, number],
    },
  }));
  const physFrozen = finish.physical("chef-prep", movedProposal).find((row) => row.id === "stockpot-soup")!;
  expect(physFrozen.motion).toBeDefined();
  expect(physFrozen.motion!.to.p).toEqual(beforePose.p);
  expect(physFrozen.motion!.to.q).toEqual(beforePose.q);
  finish.kettle.release();
});

test("StockpotFinish.reset restores displaced rim racks after release and SoupPanTransfer.reset refreshes inlet opening", async () => {
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const transfer = props.soupTransfer;
  const finish = transfer["finish"];
  const kettle = finish.kettle;
  const bindings = kettle.bindings!;
  const vegParent = bindings.vegetableRack.parent!;
  const ingParent = bindings.ingredientRack.parent!;
  const vegHome = bindings.vegetableRack.getWorldPosition(new Vector3());
  const ingHome = bindings.ingredientRack.getWorldPosition(new Vector3());
  const mouthHome = transfer["opening"].mouth.clone();
  const floorHome = transfer["opening"].fixtureFloor;

  // Case 1: reseat within 6 mm tolerance followed by release() (as reseat-kettle does) and then reset().
  kettle.mount();
  const tilted = kettle.over(kettle.opening.mouth.clone(), 0.75);
  kettle.accept(tilted);
  transfer["inlet"].update();
  expect(transfer["opening"].mouth.distanceTo(mouthHome)).toBeGreaterThan(0.05);
  const shifted: RigidPose = {
    p: [kettle.initial.p[0] + 0.004, kettle.initial.p[1] - 0.003, kettle.initial.p[2] + 0.002],
    q: kettle.initial.q,
  };
  kettle.accept(shifted);
  kettle.release();
  expect(kettle.assembly).toBe(false);
  expect(bindings.vegetableRack.getWorldPosition(new Vector3()).distanceTo(vegHome)).toBeGreaterThan(0.004);
  expect(bindings.ingredientRack.getWorldPosition(new Vector3()).distanceTo(ingHome)).toBeGreaterThan(0.004);

  transfer.reset();
  expect(bindings.vegetableRack.parent).toBe(vegParent);
  expect(bindings.ingredientRack.parent).toBe(ingParent);
  expect(bindings.vegetableRack.getWorldPosition(new Vector3()).distanceTo(vegHome)).toBeLessThan(1e-9);
  expect(bindings.ingredientRack.getWorldPosition(new Vector3()).distanceTo(ingHome)).toBeLessThan(1e-9);
  expect(transfer["opening"].mouth.distanceTo(mouthHome)).toBeLessThan(1e-9);
  expect(Math.abs(transfer["opening"].fixtureFloor - floorHome)).toBeLessThan(1e-9);

  // Case 2: mid-carry abort while racks are still mounted on the displaced pot.
  kettle.mount();
  kettle.accept({ p: [kettle.initial.p[0] - 0.05, kettle.initial.p[1], kettle.initial.p[2] + 0.04], q: kettle.initial.q });
  kettle.reset();
  expect(kettle.assembly).toBe(false);
  expect(bindings.vegetableRack.parent).toBe(vegParent);
  expect(bindings.ingredientRack.parent).toBe(ingParent);
  expect(bindings.vegetableRack.getWorldPosition(new Vector3()).distanceTo(vegHome)).toBeLessThan(1e-9);
  expect(bindings.ingredientRack.getWorldPosition(new Vector3()).distanceTo(ingHome)).toBeLessThan(1e-9);
});
