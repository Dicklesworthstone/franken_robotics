import { expect, test } from "bun:test";
import { Box3, Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { optimus } from "./figures/optimus";
import { addPack } from "./figures/three-kit";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, SERVICE_GRASP, ServiceContacts } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import {
  bodyLinkShapes,
  interpolatePose,
  type LinkMotion,
  type RigidPose,
  solidGap,
  SpatialContactWorld,
} from "./kitchen/spatial_contacts";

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
const twin = await import(new URL("twin/frob_kitchen_twin.js", assets).href);
twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
const cold = await import(new URL("twin/frob_kitchen_cold.js", assets).href);
cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold);

const idleInput = {
  source: "idle" as const,
  frame_seq: 0,
  latency_ms: 0,
  collision_risk: 0,
  steering_rad: 0,
  accel_mps2: 0,
  speed_mps: 0,
};

let g1Loaded = false;
async function setupDressingAssay(options: {
  withCrew: boolean;
  obstructCombiShelf?: boolean;
  extraStaticAabbs?: Array<{ id: string; min_m: [number, number, number]; max_m: [number, number, number] }>;
}) {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  if (!g1Loaded) {
    await MeshoptDecoder.ready;
    addPack("g1", new Uint8Array(await read("../figures/g1.bin").arrayBuffer()), MeshoptDecoder);
    g1Loaded = true;
  }
  const room = await glb("assets/commissary_catering_3200.glb");
  const scene = new Scene();
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", assets).href);
  installEquipmentContacts(room, manifest, await glb("fixtures/equipment_contacts.glb"));
  const spec = manifest.room_shell;
  const moving = createKitchenMovers(room, manifest);
  const rich = addRichKitchenProps(scene, spec.width_m, spec.depth_m, spec.ceiling_height_m);
  const contacts = new ServiceContacts(room, moving, rich, manifest.fixtures);
  const cadFleet = new KitchenCadFleet();
  scene.add(room, moving.rack, cadFleet.group);
  const map = manifestFromKitchenFiles(metadata, manifest);
  if (options.extraStaticAabbs?.length) {
    map.static_aabbs.push(...options.extraStaticAabbs);
    map.service_static_aabbs?.push(...options.extraStaticAabbs);
  }
  const controller = new CommissaryFleetController(map, "service");
  const props = await MealProps.load(stations, id => glb(`meal/${id}.glb`));
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, staff, lab, props);
  const b = new KitchenMealService(stations, lab, "hybrid", "soup-and-broccoli", "storage");
  for (const done of [
    "board-setup", "base", "water", "produce", "beans", "dry", "wash", "board", "soup-water",
    "knife", "load-veg", "return-veg-tray", "pasta-in", "drain", "pasta-pass", "broth", "beans-in",
    "broccoli-stock", "lemon-wash",
  ] as const) b.completed.add(done);
  b.side.completed.add("broccoli-stock");
  b.side.completed.add("lemon-wash");
  b.side.stage = "steaming";
  b.lots["produce"].at = "dish-return"; b.lots["produce"].kg = 0;
  b.lots["base"].at = "soup"; b.lots["base"].kg = 0;
  b.lots["beans"].at = "soup"; b.lots["beans"].kg = 0;
  b.lots["dry-pasta"].at = "pasta"; b.lots["dry-pasta"].kg = 0;
  b.lots["pasta-pan"].at = "pass"; b.lots["pasta-pan"].kg = 1.8;
  b.lots["broccoli-stock"].at = "combi";
  b.lots["side-lemons"].at = "sink"; b.lots["side-lemons"].kg = 0;
  b.lots["side-dressing"].at = "sink"; b.lots["side-dressing"].kg = b.side.cargoKg("side-dressing");
  cell.start("hybrid", "soup-and-broccoli", b);

  const id = "optimus-01";
  const robot = controller.robots.find(r => r.id === id)!;
  robot.pose.t = [2.2, 17.5, 0];
  robot.yaw_rad = Math.PI / 2;
  robot.pose.q = [0, 0, Math.sin(robot.yaw_rad / 2), Math.cos(robot.yaw_rad / 2)];
  const g1 = controller.robots.find(r => r.id === "g1-01");
  if (g1) g1.pose.t = [11.6, 5.5, 0];
  if (!options.withCrew) {
    (cell as unknown as { crew: { release: (s: string) => void; frames: () => unknown[] }; people: unknown[] }).crew.release("chef-prep");
    (cell as unknown as { crew: { release: (s: string) => void; frames: () => unknown[] }; people: unknown[] }).crew.release("chef-line");
    (cell as unknown as { crew: { frames: () => unknown[] }; people: unknown[] }).people =
      (cell as unknown as { crew: { frames: () => unknown[] } }).crew.frames();
  }
  if (options.obstructCombiShelf) {
    // Rigid pan occupying the genuine combi dressing landing shelf (X=[14.471,14.818], Y=[9.813,10.1115], Z>=1.164).
    contacts.world.addFixture("occupied-combi-dressing-shelf", [{
      shape: { kind: "box", c: [14.63, 9.96, 1.28], half: [0.14, 0.12, 0.11] },
    }]);
  }
  b.assignments.set(id, { worker: id, id: "lemon-dressing", station: "sink", phase: "collect", progress: 0 });
  props.update(b);
  return { b, cell, controller, props, cadFleet, contacts, robot, id };
}

// Recorded BLENDER [x,y,z,qx,qy,qz,qw] poses from the rejected inward sink reach (rsyxe).
const REJECTED_HIP_SWEEPS: Record<30 | 32, { hand: LinkMotion; hip: LinkMotion; maxMinGapM: number }> = {
  30: {
    hand: {
      from: { p: [2.0753136539, 18.3175866413, 0.7399700086], q: [0.2623379475, -0.0443754416, 0.7273625169, 0.6325767863] },
      to: { p: [2.0656088246, 18.3554875156, 0.7604096203], q: [0.2237195367, -0.1883639474, 0.7203276616, 0.6289647463] },
    },
    hip: {
      from: { p: [2.1855433412, 18.2468416138, 0.8910908338], q: [0.6037718007, 0.3749982356, 0.6017001217, 0.3644076009] },
      to: { p: [2.1855434058, 18.246839262, 0.8910913845], q: [0.6037711566, 0.3749994076, 0.6016992573, 0.3644088891] },
    },
    maxMinGapM: -2e-5,
  },
  32: {
    hand: {
      from: { p: [2.0776798945, 18.3190233779, 0.7400247435], q: [0.2642956542, -0.0436701659, 0.7268732415, 0.632373319] },
      to: { p: [2.068924688, 18.3550890766, 0.7592650481], q: [0.2280843168, -0.1792801954, 0.7209632573, 0.6293235556] },
    },
    hip: {
      from: { p: [2.189852018, 18.2472095508, 0.8911145694], q: [0.6086005188, 0.3766458601, 0.5962540219, 0.363626795] },
      to: { p: [2.1898526945, 18.2472076265, 0.8911142647], q: [0.6085947059, 0.3766564584, 0.5962471284, 0.3636368494] },
    },
    maxMinGapM: -5e-7,
  },
};

for (const hz of [30, 32] as const) {
  test(`the recorded ${hz} Hz inward sink dressing reach still arrests left.hand.middle.pip#2 against left.hip.pitch#1`, () => {
    const { hand, hip, maxMinGapM } = REJECTED_HIP_SWEEPS[hz];
    const body = optimus(false);
    const id = "optimus-01", hipLink = "left.hip.pitch", fingerLink = "left.hand.middle.pip";
    const housing = bodyLinkShapes(body.links.find(link => link.name === hipLink)!)[1]!;
    const knuckle = bodyLinkShapes(body.links.find(link => link.name === fingerLink)!)[2]!;
    const proposed = (t: number) => solidGap(housing, interpolatePose(hip, t), knuckle, interpolatePose(hand, t)).gap;

    // Both proposed endpoints are clear (t=0 just clear, t=1 > 14 mm), while the interior sweep intersects.
    expect(proposed(0)).toBeGreaterThan(0);
    expect(proposed(1)).toBeGreaterThan(0.014);
    let minGap = Infinity;
    for (let i = 0; i <= 200; i++) minGap = Math.min(minGap, proposed(i / 200));
    expect(minGap).toBeLessThan(maxMinGapM);

    const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
    const root: RigidPose = { p: [hip.from.p[0], hip.from.p[1], 0.966], q: [0, 0, Math.SQRT1_2, Math.SQRT1_2] };
    world.registerAgent({ id, kind: "robot", links: [{ id: hipLink, shapes: [housing] }, { id: fingerLink, shapes: [knuckle] }] });
    world.setAgentPose(id, root, { [hipLink]: hip.from, [fingerLink]: hand.from });
    const accepted = world.resolve([{ id, root: { from: root, to: root }, links: { [hipLink]: hip, [fingerLink]: hand } }]).agents.get(id)!;
    expect(accepted.fraction).toBeGreaterThan(0);
    expect(accepted.fraction).toBeLessThan(1);
    expect(accepted.contacts.some(c =>
      (c.a.link === hipLink && c.b.link === fingerLink) || (c.a.link === fingerLink && c.b.link === hipLink),
    )).toBe(true);
    expect(solidGap(housing, accepted.links[hipLink]!, knuckle, accepted.links[fingerLink]!).gap).toBeGreaterThanOrEqual(0);
  });
}

for (const [hz, obstructed] of [[30, false], [32, false], [30, true], [32, true]] as const) {
  test(
    obstructed
      ? `fitted physical assay: an occupied combi dressing shelf fails closed for Optimus at ${hz} Hz`
      : `fitted physical assay: Optimus lifts the dressed lemon caddy by two opposed pads on raised bail #13, carries > 10 m, seats it on the combi shelf and seals steam heat at ${hz} Hz`,
    async () => {
      const { b, cell, controller, props, cadFleet, contacts, id } = await setupDressingAssay({
        withCrew: false,
        obstructCombiShelf: obstructed,
      });
      const caddy = props.cargo.get("side-dressing")!;
      const startPos = caddy.getWorldPosition(new Vector3());
      const dt = 1 / hz;
      let packet = controller.snapshot();
      let raisedBailShape: number | undefined;
      let heldTicks = 0, bailTicks = 0, unopposed = 0, maxCarryM = 0;
      let minRigidGapM = Infinity, hipHits = 0, sinkViolations = 0;
      let supportedOnCombi = false, shelfBlockedHits = 0, sealedSteam = false;

      const maxSeconds = obstructed ? 75 : 185;
      for (let tick = 0; tick < hz * maxSeconds; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        if (tick % hz === 0) cell.advanceCooking();
        if (raisedBailShape === undefined) {
          const staffHandles = contacts.grasp.handleOf("side-dressing", "staff");
          if (staffHandles.length) raisedBailShape = staffHandles.at(-1);
        }

        const res = contacts.last?.agents.get(id);
        if (res) {
          for (const c of res.contacts) {
            if (!c.compliant && c.gap_m < minRigidGapM) minRigidGapM = c.gap_m;
            if (c.a.agent === id && c.b.agent === id &&
              ((c.a.link?.includes("hand") && c.b.link?.includes("hip")) ||
                (c.b.link?.includes("hand") && c.a.link?.includes("hip")))) {
              hipHits++;
            }
            const hitA = c.a.fixture ?? c.a.agent;
            const hitB = c.b.fixture ?? c.b.agent;
            if (b.lots["side-dressing"].holder === id &&
              (hitA === "fx_sink_3comp_1" || hitA === "rinse-sprayer" || hitA === "rinse-supply" ||
                hitB === "fx_sink_3comp_1" || hitB === "rinse-sprayer" || hitB === "rinse-supply") &&
              !c.compliant && c.gap_m < -1e-6) {
              sinkViolations++;
            }
            if (obstructed && c.b.fixture === "occupied-combi-dressing-shelf") {
              shelfBlockedHits++;
            }
          }
        }

        if (b.lots["side-dressing"].holder === id) {
          heldTicks++;
          maxCarryM = Math.max(maxCarryM, caddy.getWorldPosition(new Vector3()).distanceTo(startPos));
          const witness = contacts.grasp.pinchWitnesses(id, "side-dressing", cadFleet, contacts.world.skin);
          const bothOnSameRaisedBail = Boolean(
            witness &&
            raisedBailShape !== undefined &&
            witness.index.a.shape === 2 &&
            witness.thumb.a.shape === 2 &&
            witness.index.b.shape === raisedBailShape &&
            witness.thumb.b.shape === raisedBailShape,
          );
          if (bothOnSameRaisedBail) bailTicks++;
          else unopposed++;
          supportedOnCombi ||= contacts.supportsPlacement("side-dressing", id, stations.combi.fixture);
        }

        const heat = contacts.applianceHeat();
        if (!obstructed && b.completed.has("lemon-dressing") && (contacts.applianceDoors().combi ?? 1) < 1e-3 &&
          heat.steamOn && b.side.steamHeatJ > 0) {
          sealedSteam = true;
          break;
        }
        if (obstructed && shelfBlockedHits > hz) break;
      }

      const diag = JSON.stringify({
        hz, obstructed, raisedBailShape, heldTicks, bailTicks, unopposed,
        maxCarryM: +maxCarryM.toFixed(2), minRigidGapM: +minRigidGapM.toFixed(6),
        hipHits, sinkViolations, supportedOnCombi, shelfBlockedHits,
        completed: b.completed.has("lemon-dressing"),
        owner: b.history.find(h => h.id === "lemon-dressing")?.worker,
        door: contacts.applianceDoors().combi,
        steamOn: contacts.applianceHeat().steamOn,
        steamHeatJ: b.side.steamHeatJ,
      });

      expect(raisedBailShape, diag).toBe(13);
      expect(heldTicks, diag).toBeGreaterThan(hz * 20);
      expect(unopposed, diag).toBe(0);
      expect(bailTicks, diag).toBe(heldTicks);
      expect(minRigidGapM, diag).toBeGreaterThanOrEqual(-1e-6);
      expect(hipHits, diag).toBe(0);
      expect(sinkViolations, diag).toBe(0);
      expect(maxCarryM, diag).toBeGreaterThan(10);

      if (obstructed) {
        expect(shelfBlockedHits, diag).toBeGreaterThan(hz);
        expect(b.completed.has("lemon-dressing"), diag).toBe(false);
        expect(supportedOnCombi, diag).toBe(false);
      } else {
        expect(supportedOnCombi, diag).toBe(true);
        expect(b.completed.has("lemon-dressing"), diag).toBe(true);
        expect(b.history.find(h => h.id === "lemon-dressing")?.worker, diag).toBe(id);
        expect(contacts.applianceDoors().combi, diag).toBeLessThan(1e-3);
        expect(sealedSteam, diag).toBe(true);
        expect(b.side.steamHeatJ, diag).toBeGreaterThan(0);
      }
      cell.dispose();
    },
    240_000,
  );
}

test("a permanently obstructed Optimus at the sink fails closed and leaves the unheld dressing caddy for P50 chef-prep to deliver", async () => {
  const { b, cell, controller, props, cadFleet, contacts, id } = await setupDressingAssay({ withCrew: true });
  const caddy = props.cargo.get("side-dressing")!;
  const startBox = new Box3().setFromObject(caddy, true);
  // Permanent rigid barrier on the east edge of the sink apron (X = [2.56, 2.64], Y = [18.50, 18.58],
  // Z = [0.77, 0.91]), blocking Optimus's broader right-hand stance when leaning into dock [2.33, 18.22]
  // while staying > 22 cm clear of P50 chef-prep's entire sink pickup and withdrawal envelope.
  contacts.world.addFixture("sink-optimus-guard", [{
    shape: { kind: "box", c: [2.60, 18.54, 0.84], half: [0.04, 0.04, 0.07] },
  }]);

  const dt = 1 / 30;
  let packet = controller.snapshot();
  let robotHeld = false, cookHeld = false, minRigidGapM = Infinity;
  let handoffRecorded = false, cookSupportedCombi = false;

  for (let tick = 0; tick < 30 * 180; tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleInput);
    cell.afterStep(packet);
    if (tick % 30 === 0) cell.advanceCooking();

    const res = contacts.last?.agents.get(id);
    if (res) {
      for (const c of res.contacts) {
        if (!c.compliant && c.gap_m < minRigidGapM) minRigidGapM = c.gap_m;
      }
    }
    const holder = b.lots["side-dressing"].holder;
    if (holder === id) robotHeld = true;
    if (holder === "chef-prep") {
      cookHeld = true;
      cookSupportedCombi ||= contacts.supportsPlacement("side-dressing", "chef-prep", stations.combi.fixture);
    }
    if (b.pickupHandoffs.some(h => h.job === "lemon-dressing" && h.worker === id)) {
      handoffRecorded = true;
    }
    if (b.completed.has("lemon-dressing") && (contacts.applianceDoors().combi ?? 1) < 1e-3) break;
  }

  const diag = JSON.stringify({
    robotHeld, cookHeld, handoffRecorded, cookSupportedCombi,
    minRigidGapM: +minRigidGapM.toFixed(6),
    handoffs: b.pickupHandoffs,
    owner: b.history.find(h => h.id === "lemon-dressing")?.worker,
    completed: b.completed.has("lemon-dressing"),
    lot: b.lots["side-dressing"],
    startY: startBox.min.y,
  });

  expect(minRigidGapM, diag).toBeGreaterThanOrEqual(-1e-6);
  expect(robotHeld, diag).toBe(false);
  expect(handoffRecorded, diag).toBe(true);
  expect(cookHeld, diag).toBe(true);
  expect(b.completed.has("lemon-dressing"), diag).toBe(true);
  expect(b.history.find(h => h.id === "lemon-dressing")?.worker, diag).toBe("chef-prep");
  expect(cookSupportedCombi, diag).toBe(true);
  expect(contacts.grasp.opposedPinch(id, "side-dressing", cadFleet)).toBe(false);
  cell.dispose();
}, 240_000);

test("exhausted unilateral compliant pad travel on side-dressing fails closed and hands off to P50 chef-prep", async () => {
  const { b, cell, controller, props, cadFleet, contacts, id } = await setupDressingAssay({ withCrew: true });
  const grip = props.cargoGripWorld("side-dressing", new Vector3(), "cook")!;
  // Command an offset unilateral approach (+20 mm up, +20 mm south -> 28.3 mm miss) until handoff
  // so only left.hand.index.pip#2 loads compliantly (-2.00 mm) on raised bail #13 while thumb stays in air.
  const unilateralTarget = grip.clone().add(new Vector3(0, 0.020, 0.020));
  const dt = 1 / 30;
  let packet = controller.snapshot();
  let robotHeld = false, cookHeld = false, sawCompliantPadStop = false;
  let cookSupportedCombi = false, minRigidGapM = Infinity;
  const internals = cell as unknown as {
    claimedTarget: Map<string, Vector3>;
    handStages: Map<string, { step: number; closing?: boolean }>;
  };

  for (let tick = 0; tick < 30 * 180; tick++) {
    if (!b.pickupHandoffs.length && b.assignments.get(id)?.id === "lemon-dressing") {
      const stage = internals.handStages.get(id);
      if (stage && stage.step >= 2) {
        internals.claimedTarget.set(id, unilateralTarget.clone());
        stage.closing = false;
      }
    }
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleInput);
    cell.afterStep(packet);
    if (tick % 30 === 0) cell.advanceCooking();

    const res = contacts.last?.agents.get(id);
    if (res) {
      for (const c of res.contacts) {
        if (!c.compliant && c.gap_m < minRigidGapM) minRigidGapM = c.gap_m;
      }
      if (!b.pickupHandoffs.length && res.fraction < 0.02 &&
        res.contacts.some(c => c.compliant && c.a.agent === id && c.b.fixture === "vessel:side-dressing") &&
        !res.contacts.some(c => !c.compliant && c.a.agent === id)) {
        sawCompliantPadStop = true;
      }
    }
    const holder = b.lots["side-dressing"].holder;
    if (holder === id) robotHeld = true;
    if (holder === "chef-prep") {
      cookHeld = true;
      cookSupportedCombi ||= contacts.supportsPlacement("side-dressing", "chef-prep", stations.combi.fixture);
    }
    if (b.completed.has("lemon-dressing") && (contacts.applianceDoors().combi ?? 1) < 1e-3) break;
  }

  const diag = JSON.stringify({
    robotHeld, cookHeld, sawCompliantPadStop, cookSupportedCombi,
    minRigidGapM: +minRigidGapM.toFixed(6),
    handoffs: b.pickupHandoffs,
    owner: b.history.find(h => h.id === "lemon-dressing")?.worker,
    completed: b.completed.has("lemon-dressing"),
    lot: b.lots["side-dressing"],
  });

  expect(minRigidGapM, diag).toBeGreaterThanOrEqual(-1e-6);
  expect(robotHeld, diag).toBe(false);
  expect(sawCompliantPadStop, diag).toBe(true);
  expect(b.pickupHandoffs, diag).toEqual([expect.objectContaining({
    job: "lemon-dressing",
    worker: id,
    fixture: "pad:vessel:side-dressing",
  })]);
  expect(cookHeld, diag).toBe(true);
  expect(b.completed.has("lemon-dressing"), diag).toBe(true);
  expect(b.history.find(h => h.id === "lemon-dressing")?.worker, diag).toBe("chef-prep");
  expect(cookSupportedCombi, diag).toBe(true);
  expect(contacts.grasp.opposedPinch(id, "side-dressing", cadFleet)).toBe(false);
  cell.dispose();
}, 240_000);

for (const hz of [30, 32]) {
  test(`Optimus approaches the cooler apron directly from the latch side at ${hz} Hz`, async () => {
    const {cell, controller, contacts, id} = await setupDressingAssay({withCrew: true});
    try {
      cell.start("hybrid", "minestrone", "storage");
      const robot = controller.robots.find(r => r.id === id)!;
      cell.beforeStep(1 / hz, controller.snapshot());
      expect(robot.goal_waypoint).toBe("Collect chilled vegetables");
      const path = robot.active_path;
      // From the staging bay the open leaf is on the far side of the dock.
      // A spurious sideways waypoint changes the loaded stance at the sink.
      expect(path).toHaveLength(2);
      const [apron, dock] = path;
      expect(robot.pose.t[1]).toBeGreaterThan(dock![1]);
      expect(apron![1]).toBeCloseTo(dock![1], 5);
      expect(apron![0] - dock![0]).toBeCloseTo(1.65, 5);
      // The opening leaf briefly crosses the *second* leg, but the first
      // leg to the apron is clear. Don't cancel a planted step to that apron.
      let swung = false;
      for (let i = 0; i < Math.ceil(hz / 2); i++) {
        const packet = controller.step(1 / hz, idleInput);
        cell.afterStep(packet);
        cell.beforeStep(1 / hz, packet);
        const angle = contacts.applianceDoors().cooler ?? 0;
        if (angle > .1 && angle < 1) swung = true;
        expect(robot.goal_waypoint).toBe("Collect chilled vegetables");
        expect(robot.active_path).toEqual(path);
      }
      expect(swung).toBe(true);
    } finally {
      cell.dispose();
    }
  });

  test(`Optimus approaching the open walk-in cooler from the south clears the 110-deg door leaf at ${hz} Hz`, async () => {
    const { b, cell, controller, props, cadFleet, contacts, id } = await setupDressingAssay({ withCrew: false });
    // Restore side-lemons to the cooler shelf and start Optimus southeast of the swinging cooler leaf
    // (the geometry where a 0.65 m apron routed into fx_walkin_cooler_14x16_cam_door).
    b.completed.delete("lemon-wash");
    b.side.completed.delete("lemon-wash");
    b.lots["side-lemons"].at = "cooler";
    b.lots["side-lemons"].holder = null as string | null;
    b.lots["side-lemons"].kg = 1.68;
    b.assignments.clear();
    const r = controller.robots.find(x => x.id === id)!;
    r.pose.t = [6.30, 1.50, 0];
    r.yaw_rad = 2.2;
    r.pose.q = [0, 0, Math.sin(1.1), Math.cos(1.1)];
    const dog = controller.robots.find(x => x.id === "quad-arm-01");
    if (dog) {
      dog.pose.t = [13.71, 10.32, 0];
      dog.yaw_rad = -Math.PI / 2;
      dog.pose.q = [0, 0, -Math.SQRT1_2, Math.SQRT1_2];
      (cell as unknown as { waiting: Map<string, [number, number]> }).waiting.set("quad-arm-01", [13.71, 10.32]);
    }
    b.assignments.set(id, { worker: id, id: "lemon-wash", station: "cooler", phase: "collect", progress: 0 });
    props.update(b);
    const dt = 1 / hz;
    let packet = controller.snapshot();
    let doorHits = 0, heldTicks = 0, unopposed = 0;
    let holder: string | null = null;
    for (let tick = 0; tick < hz * 35 && holder !== id; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleInput);
      cell.afterStep(packet);
      const res = contacts.last?.agents.get(id);
      if (res && res.fraction < 0.02 &&
        res.contacts.some(c =>
          (c.a.agent ?? c.a.fixture) === "fx_walkin_cooler_14x16_cam_door" ||
          (c.b.agent ?? c.b.fixture) === "fx_walkin_cooler_14x16_cam_door")) {
        doorHits++;
      }
      holder = b.lots["side-lemons"].holder;
      if (holder === id) {
        heldTicks++;
        if (!contacts.grasp.opposedPinch(id, "side-lemons", cadFleet)) unopposed++;
      }
    }
    expect(doorHits).toBe(0);
    expect(holder).toBe(id);
    expect(heldTicks).toBeGreaterThan(0);
    expect(unopposed).toBe(0);
    cell.dispose();
  }, 180_000);

  test(`Optimus approaching the open walk-in freezer from the southwest clears the 110-deg door leaf at ${hz} Hz`, async () => {
    const { b, cell, controller, props, contacts, id } = await setupDressingAssay({ withCrew: false });
    b.completed.delete("broccoli-stock");
    b.side.completed.delete("broccoli-stock");
    b.lots["broccoli-stock"].at = "freezer";
    b.lots["broccoli-stock"].holder = null as string | null;
    b.assignments.clear();
    const r = controller.robots.find(x => x.id === id)!;
    // Start southwest of the freezer apron so a straight diagonal to [6.27, 6.86] would cross
    // fx_walkin_freezer_10x14_cam_door (the geometry hit during the unseeded cold hybrid shift).
    r.pose.t = [5.35, 4.50, 0];
    r.yaw_rad = Math.PI / 2;
    r.pose.q = [0, 0, Math.SQRT1_2, Math.SQRT1_2];
    b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
    props.update(b);
    const dt = 1 / hz;
    let packet = controller.snapshot();
    let doorHits = 0, reachedDock = false;
    for (let tick = 0; tick < hz * 25 && !reachedDock; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleInput);
      cell.afterStep(packet);
      const res = contacts.last?.agents.get(id);
      if (res && res.fraction < 0.02 &&
        res.contacts.some(c =>
          (c.a.agent ?? c.a.fixture) === "fx_walkin_freezer_10x14_cam_door" ||
          (c.b.agent ?? c.b.fixture) === "fx_walkin_freezer_10x14_cam_door")) {
        doorHits++;
      }
      if (Math.hypot(r.pose.t[0] - 4.62, r.pose.t[1] - 6.86) < 0.12) reachedDock = true;
    }
    expect(doorHits).toBe(0);
    expect(reachedDock).toBe(true);
    cell.dispose();
  }, 180_000);

  test(`Optimus boxed behind the open 110-deg freezer door leaf holds without obstructed waypoints and replans once clear at ${hz} Hz`, async () => {
    // Case 1: Single-worker room (blocks.length === 0). A parked rack seals the east gap between
    // walkin-cooler-14x16 (y<=4.77) and the open 110-deg freezer leaf (y>=5.81), boxing Optimus
    // inside [4.27..5.15, 4.77..5.81]. Once the leaf opens, both pathClearOfWalkInDoors and
    // routeAroundCrew must hold cleanly without issuing any waypoint through the leaf, then replan
    // and walk out as soon as the freezer door closes.
    const single = await setupDressingAssay({
      withCrew: false,
      extraStaticAabbs: [{ id: "parked-freezer-pocket-rack", min_m: [5.15, 4.77, 0], max_m: [5.85, 5.85, 1.9] }],
    });
    try {
      const { b, cell, controller, props, contacts, id } = single;
      b.completed.delete("broccoli-stock");
      b.side.completed.delete("broccoli-stock");
      b.lots["broccoli-stock"].at = "freezer";
      b.lots["broccoli-stock"].holder = null as string | null;
      b.assignments.clear();
      const r = controller.robots.find(x => x.id === id)!;
      const dog = controller.robots.find(x => x.id === "quad-arm-01")!;
      r.pose.t = [4.72, 5.28, 0];
      r.yaw_rad = Math.PI / 2;
      r.pose.q = [0, 0, Math.SQRT1_2, Math.SQRT1_2];
      dog.pose.t = [15.0, 17.0, 0];
      const waiting = (cell as unknown as { waiting: Map<string, [number, number]> }).waiting;
      waiting.set(id, [4.72, 5.28]);
      // Mirror the static rack in the contact world as a real rigid obstacle.
      contacts.world.addFixture("parked-freezer-pocket-rack", [{
        shape: { kind: "box", c: [5.50, 5.31, 0.95], half: [0.35, 0.54, 0.95] },
      }]);
      // Open the freezer cam door to 110 deg while Optimus stands still in the pocket.
      b.assignments.set("quad-arm-01", { worker: "quad-arm-01", id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      props.update(b);
      const dt = 1 / hz;
      let packet = controller.snapshot();
      for (let tick = 0; tick < hz * 4 && (contacts.applianceDoors().freezer ?? 0) < 1.8; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
      }
      expect(contacts.applianceDoors().freezer).toBeGreaterThan(1.8);

      // Now leave Optimus as the sole worker in the room (blocks.length === 0) and dispatch it to the freezer.
      controller.robots.splice(0, controller.robots.length, r);
      b.assignments.clear();
      b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      (cell as unknown as { routes: Map<string, string> }).routes.clear();
      packet = controller.snapshot();
      let doorHits = 0, heldWhileOpen = false;
      for (let tick = 0; tick < hz * 3; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        const res = contacts.last?.agents.get(id);
        if (res && res.fraction < 0.02 &&
          res.contacts.some(c =>
            (c.a.agent ?? c.a.fixture) === "fx_walkin_freezer_10x14_cam_door" ||
            (c.b.agent ?? c.b.fixture) === "fx_walkin_freezer_10x14_cam_door")) {
          doorHits++;
        }
        if ((contacts.applianceDoors().freezer ?? 0) > 1.8 && r.goal_waypoint === "Hold for open walk-in door") {
          heldWhileOpen = true;
        }
      }
      expect(contacts.applianceDoors().freezer).toBeGreaterThan(1.8);
      expect(doorHits).toBe(0);
      expect(heldWhileOpen, `wp=${r.goal_waypoint} pos=${JSON.stringify(r.pose.t.slice(0,2))} path=${JSON.stringify(r.active_path)} route=${(cell as unknown as { routes: Map<string, string> }).routes.get(id)}`).toBe(true);
      expect(r.goal_waypoint).toBe("Hold for open walk-in door");
      expect(Math.hypot(r.pose.t[0] - 4.72, r.pose.t[1] - 5.28)).toBeLessThan(0.06);

      // Reassign Optimus to a non-freezer job so the freezer door closes; once clear it must replan and exit north.
      b.assignments.set(id, { worker: id, id: "board", station: "board", phase: "collect", progress: 0 });
      let replanned = false;
      for (let tick = 0; tick < hz * 8; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        if ((contacts.applianceDoors().freezer ?? 0) <= 0.1 && r.goal_waypoint !== "Hold for open walk-in door" && r.pose.t[1] > 5.85) {
          replanned = true;
          break;
        }
      }
      expect(replanned).toBe(true);
    } finally {
      single.cell.dispose();
    }

    // Case 2: Multi-worker room where g1 physically seals the east gap beside the open 110-deg leaf;
    // Optimus holds cleanly while boxed in, then replans and walks out around the leaf once g1 walks clear.
    const multi = await setupDressingAssay({ withCrew: false });
    try {
      const { b, cell, controller, props, contacts, id } = multi;
      b.completed.delete("broccoli-stock");
      b.side.completed.delete("broccoli-stock");
      b.lots["broccoli-stock"].at = "freezer";
      b.lots["broccoli-stock"].holder = null as string | null;
      b.assignments.clear();
      const r = controller.robots.find(x => x.id === id)!;
      const g1 = controller.robots.find(x => x.id === "g1-01")!;
      const dog = controller.robots.find(x => x.id === "quad-arm-01")!;
      r.pose.t = [4.75, 5.25, 0];
      r.yaw_rad = 0;
      r.pose.q = [0, 0, 0, 1];
      g1.pose.t = [5.80, 5.25, 0];
      g1.yaw_rad = 0;
      g1.pose.q = [0, 0, 0, 1];
      dog.pose.t = [15.0, 17.0, 0];
      const waiting = (cell as unknown as { waiting: Map<string, [number, number]> }).waiting;
      waiting.set(id, [4.75, 5.25]);
      waiting.set("g1-01", [5.80, 5.25]);
      // Open the freezer door to 110 deg while Optimus waits in the pocket, then dispatch Optimus to board.
      b.assignments.set("quad-arm-01", { worker: "quad-arm-01", id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      props.update(b);
      const dt = 1 / hz;
      let packet = controller.snapshot();
      for (let tick = 0; tick < hz * 4 && (contacts.applianceDoors().freezer ?? 0) < 1.8; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
      }
      expect(contacts.applianceDoors().freezer).toBeGreaterThan(1.8);
      b.assignments.set(id, { worker: id, id: "board", station: "board", phase: "collect", progress: 0 });
      (cell as unknown as { routes: Map<string, string> }).routes.clear();
      let doorHits = 0, heldWhileBoxed = false;
      for (let tick = 0; tick < hz * 3; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        const res = contacts.last?.agents.get(id);
        if (res && res.fraction < 0.02 &&
          res.contacts.some(c =>
            (c.a.agent ?? c.a.fixture) === "fx_walkin_freezer_10x14_cam_door" ||
            (c.b.agent ?? c.b.fixture) === "fx_walkin_freezer_10x14_cam_door")) {
          doorHits++;
        }
        if ((contacts.applianceDoors().freezer ?? 0) > 1.8 && r.goal_waypoint === "Hold for open walk-in door") {
          heldWhileBoxed = true;
        }
      }
      expect(contacts.applianceDoors().freezer).toBeGreaterThan(1.8);
      expect(doorHits).toBe(0);
      expect(heldWhileBoxed).toBe(true);
      expect(r.goal_waypoint).toBe("Hold for open walk-in door");

      // Walk g1 east out of the gap; Optimus must replan around the still-open 110-deg leaf and exit east.
      waiting.set("g1-01", [9.0, 5.30]);
      (cell as unknown as { routes: Map<string, string> }).routes.delete("g1-01");
      let resumed = false;
      for (let tick = 0; tick < hz * 12; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        const res = contacts.last?.agents.get(id);
        if (res && res.fraction < 0.02 &&
          res.contacts.some(c =>
            (c.a.agent ?? c.a.fixture) === "fx_walkin_freezer_10x14_cam_door" ||
            (c.b.agent ?? c.b.fixture) === "fx_walkin_freezer_10x14_cam_door")) {
          doorHits++;
        }
        if (r.goal_waypoint !== "Hold for open walk-in door" && r.pose.t[0] > 5.35) {
          resumed = true;
          break;
        }
      }
      const diag2 = `wp=${r.goal_waypoint} pos=${JSON.stringify(r.pose.t.slice(0,2))} g1=${JSON.stringify(g1.pose.t.slice(0,2))} path=${JSON.stringify(r.active_path)} hits=${doorHits}`;
      expect(doorHits, diag2).toBe(0);
      expect(resumed, diag2).toBe(true);
    } finally {
      multi.cell.dispose();
    }
  }, 180_000);

  test(`Optimus hands off broccoli-stock after hip-finger self-contact and clears the freezer for quad-arm-01 at ${hz} Hz`, async () => {
    const { b, cell, controller, props, id } = await setupDressingAssay({ withCrew: false });
    try {
      b.completed.delete("broccoli-stock");
      b.side.completed.delete("broccoli-stock");
      b.lots["broccoli-stock"].at = "freezer";
      b.lots["broccoli-stock"].holder = null as string | null;
      b.assignments.clear();
      const r = controller.robots.find(x => x.id === id)!;
      const dog = controller.robots.find(x => x.id === "quad-arm-01")!;
      r.pose.t = [6.22, 3.75, 0];
      r.yaw_rad = -1.888;
      r.pose.q = [0, 0, Math.sin(-0.944), Math.cos(-0.944)];
      dog.pose.t = [6.79, 0.66, 0];
      dog.yaw_rad = 3.103;
      dog.pose.q = [0, 0, Math.sin(1.5515), Math.cos(1.5515)];
      b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      props.update(b);
      const dt = 1 / hz;
      let packet = controller.snapshot();
      let reassigned = false;
      for (let tick = 0; tick < hz * 35; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        if (b.assignments.get("quad-arm-01")?.id === "broccoli-stock" && r.pose.t[0] > 5.8) {
          reassigned = true;
          break;
        }
      }
      expect(b.pickupHandoffs.some(h => h.job === "broccoli-stock" && h.worker === id && h.fixture.includes("left.hip.pitch"))).toBe(true);
      expect((cell as unknown as { releasing: Map<string, unknown> }).releasing.has(id)).toBe(false);
      expect(reassigned).toBe(true);
    } finally {
      cell.dispose();
    }
  }, 180_000);

  test(`Optimus aligned on a mid-swing freezer doorway enters straight and enforces broccoli-stock grasp at ${hz} Hz`, async () => {
    expect(SERVICE_GRASP.enforce!("optimus", "optimus-01", "broccoli-stock")).toBe(true);
    const { b, cell, controller, props, id } = await setupDressingAssay({ withCrew: false });
    try {
      b.completed.delete("broccoli-stock");
      b.side.completed.delete("broccoli-stock");
      b.lots["broccoli-stock"].at = "freezer";
      b.lots["broccoli-stock"].holder = null as string | null;
      b.assignments.clear();
      const r = controller.robots.find(x => x.id === id)!;
      const dog = controller.robots.find(x => x.id === "quad-arm-01")!;
      r.pose.t = [6.22, 6.8612, 0];
      r.yaw_rad = 3.14135;
      r.pose.q = [0, 0, Math.sin(3.14135 / 2), Math.cos(3.14135 / 2)];
      dog.pose.t = [6.79, 0.66, 0];
      dog.yaw_rad = 3.103;
      dog.pose.q = [0, 0, Math.sin(1.5515), Math.cos(1.5515)];
      b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      props.update(b);
      const dt = 1 / hz;
      let packet = controller.snapshot();
      let maxApproachLateralM = 0;
      let everHeldByOptimus = false;
      let reassigned = false;
      for (let tick = 0; tick < hz * 25; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        if (b.assignments.get(id)?.id === "broccoli-stock") {
          maxApproachLateralM = Math.max(maxApproachLateralM, Math.abs(r.pose.t[1] - 6.8645));
        }
        if (b.lots["broccoli-stock"].holder === id) everHeldByOptimus = true;
        if (b.assignments.get("quad-arm-01")?.id === "broccoli-stock") {
          reassigned = true;
          break;
        }
      }
      expect(maxApproachLateralM).toBeLessThan(0.12);
      expect(everHeldByOptimus).toBe(false);
      expect(reassigned).toBe(true);
    } finally {
      cell.dispose();
    }
  }, 180_000);

  test(`Optimus hands off broccoli-stock after a stage-1 rigid knuckle stop, retracts with held fingers, and clears the freezer for quad-arm-01 at ${hz} Hz`, async () => {
    const { b, cell, controller, props, cadFleet, contacts, id } = await setupDressingAssay({ withCrew: false });
    try {
      b.completed.delete("broccoli-stock");
      b.side.completed.delete("broccoli-stock");
      b.lots["broccoli-stock"].at = "freezer";
      b.lots["broccoli-stock"].holder = null as string | null;
      b.assignments.clear();
      const r = controller.robots.find(x => x.id === id)!;
      const dog = controller.robots.find(x => x.id === "quad-arm-01")!;
      r.pose.t = [7.00, 6.8612, 0];
      r.yaw_rad = 3.14135;
      r.pose.q = [0, 0, Math.sin(3.14135 / 2), Math.cos(3.14135 / 2)];
      dog.pose.t = [6.6806, 0.6677, 0];
      dog.yaw_rad = 3.103;
      dog.pose.q = [0, 0, Math.sin(dog.yaw_rad / 2), Math.cos(dog.yaw_rad / 2)];
      (cell as unknown as { waiting: Map<string, [number, number]> }).waiting.set(id, [9.116, 5.759]);
      b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
      props.update(b);
      const dt = 1 / hz;
      let packet = controller.snapshot();
      let maxStage = -1;
      let firstStage1VesselHitS: number | undefined;
      let everHeldByOptimus = false;
      let dogHeld = false;
      let dogOpposedPinch = false;
      let optClearedX = 0;
      let doorHits = 0;
      let minRigidGapM = Infinity;
      for (let tick = 0; tick < hz * 60; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        const snap = cell.snapshot()!;
        const assign = snap.assignments.find(x => x.id === "broccoli-stock");
        const res = contacts.last?.agents.get(id);
        if (res) {
          for (const c of res.contacts) {
            if (!c.compliant && c.gap_m < minRigidGapM) minRigidGapM = c.gap_m;
          }
          if (res.fraction < 0.02 && res.contacts.some(c =>
            (c.a.agent ?? c.a.fixture) === "fx_walkin_freezer_10x14_cam_door" ||
            (c.b.agent ?? c.b.fixture) === "fx_walkin_freezer_10x14_cam_door")) {
            doorHits++;
          }
        }
        if (assign?.worker === id) {
          if ((assign.approachStage ?? -1) > maxStage) maxStage = assign.approachStage!;
          if (assign.approachStage === 1 && res && res.fraction < 0.02 &&
            res.contacts.some(c => !c.compliant && c.a.agent === id && c.b.fixture === "vessel:broccoli-stock")) {
            firstStage1VesselHitS ??= b.elapsedS;
          }
        }
        if (b.pickupHandoffs.length) optClearedX = Math.max(optClearedX, r.pose.t[0]!);
        if (b.lots["broccoli-stock"].holder === id) everHeldByOptimus = true;
        if (b.lots["broccoli-stock"].holder === "quad-arm-01") {
          dogHeld = true;
          dogOpposedPinch = contacts.grasp.opposedPinch("quad-arm-01", "broccoli-stock", cadFleet);
          break;
        }
      }
      const handoff = b.pickupHandoffs.find(h => h.job === "broccoli-stock" && h.worker === id);
      const diag = JSON.stringify({
        hz, maxStage, firstStage1VesselHitS, handoff, everHeldByOptimus, dogHeld, dogOpposedPinch,
        optClearedX: +optClearedX.toFixed(3), doorHits, minRigidGapM: +minRigidGapM.toFixed(6),
        releasing: (cell as unknown as { releasing: Map<string, unknown> }).releasing.has(id),
      });
      expect(maxStage, diag).toBe(1);
      expect(firstStage1VesselHitS, diag).toBeDefined();
      expect(handoff, diag).toEqual(expect.objectContaining({
        job: "broccoli-stock",
        worker: id,
        fixture: "vessel:broccoli-stock",
      }));
      expect((handoff?.atS ?? 0) - (firstStage1VesselHitS ?? 0), diag).toBeGreaterThanOrEqual(7.95);
      expect(everHeldByOptimus, diag).toBe(false);
      expect((cell as unknown as { releasing: Map<string, unknown> }).releasing.has(id), diag).toBe(false);
      expect(doorHits, diag).toBe(0);
      expect(optClearedX, diag).toBeGreaterThan(5.8);
      expect(minRigidGapM, diag).toBeGreaterThanOrEqual(-1e-6);
      expect(dogHeld, diag).toBe(true);
      expect(dogOpposedPinch, diag).toBe(true);
    } finally {
      cell.dispose();
    }
  }, 180_000);

  if (hz === 30) {
    test("a stage-1 rigid knuckle stop on broccoli-stock fails closed when no replacement carrier is free", async () => {
      const { b, cell, controller, props, contacts, id } = await setupDressingAssay({ withCrew: false });
      try {
        b.completed.delete("broccoli-stock");
        b.side.completed.delete("broccoli-stock");
        b.lots["broccoli-stock"].at = "freezer";
        b.lots["broccoli-stock"].holder = null as string | null;
        b.assignments.clear();
        const r = controller.robots.find(x => x.id === id)!;
        controller.robots.splice(0, controller.robots.length, r);
        r.pose.t = [7.00, 6.8612, 0];
        r.yaw_rad = 3.14135;
        r.pose.q = [0, 0, Math.sin(3.14135 / 2), Math.cos(3.14135 / 2)];
        b.assignments.set(id, { worker: id, id: "broccoli-stock", station: "freezer", phase: "collect", progress: 0 });
        props.update(b);
        const dt = 1 / 30;
        let packet = controller.snapshot();
        let firstStage1VesselHitS: number | undefined;
        let minRigidGapM = Infinity;
        for (let tick = 0; tick < 30 * 20; tick++) {
          cell.beforeStep(dt, packet);
          packet = controller.step(dt, idleInput);
          cell.afterStep(packet);
          const snap = cell.snapshot()!;
          const assign = snap.assignments.find(x => x.id === "broccoli-stock");
          const res = contacts.last?.agents.get(id);
          if (res) {
            for (const c of res.contacts) {
              if (!c.compliant && c.gap_m < minRigidGapM) minRigidGapM = c.gap_m;
            }
            if (assign?.worker === id && assign.approachStage === 1 && res.fraction < 0.02 &&
              res.contacts.some(c => !c.compliant && c.a.agent === id && c.b.fixture === "vessel:broccoli-stock")) {
              firstStage1VesselHitS ??= b.elapsedS;
            }
          }
        }
        expect(firstStage1VesselHitS).toBeDefined();
        expect(b.elapsedS - (firstStage1VesselHitS ?? Infinity)).toBeGreaterThanOrEqual(9);
        expect(b.pickupHandoffs).toHaveLength(0);
        expect(b.lots["broccoli-stock"].holder).toBeNull();
        expect(b.assignments.get(id)?.id).toBe("broccoli-stock");
        expect(minRigidGapM).toBeGreaterThanOrEqual(-1e-6);
      } finally {
        cell.dispose();
      }
    }, 180_000);
  }

  test(`Optimus clears a standing P95 cook south of the holding cabinet after combi dressing placement at ${hz} Hz`, async () => {
    const { b, cell, controller, props, contacts, id } = await setupDressingAssay({ withCrew: true });
    try {
      const rOpt = controller.robots.find(r => r.id === id)!;
      rOpt.pose.t = [2.28055, 18.2472, 0];
      rOpt.yaw_rad = 1.57244;
      rOpt.pose.q = [0, 0, Math.sin(rOpt.yaw_rad / 2), Math.cos(rOpt.yaw_rad / 2)];
      const rG1 = controller.robots.find(r => r.id === "g1-01")!;
      rG1.pose.t = [11.6357, 7.1908, 0];
      rG1.yaw_rad = -1.6992;
      rG1.pose.q = [0, 0, Math.sin(rG1.yaw_rad / 2), Math.cos(rG1.yaw_rad / 2)];
      const rDog = controller.robots.find(r => r.id === "quad-arm-01")!;
      rDog.pose.t = [7.0008, 0.7644, 0];
      rDog.yaw_rad = -2.7811;
      rDog.pose.q = [0, 0, Math.sin(rDog.yaw_rad / 2), Math.cos(rDog.yaw_rad / 2)];
      const priv = cell as unknown as {
        crew: Record<string, unknown> & { frames: () => unknown[] };
        people: unknown[];
        waiting: Map<string, [number, number]>;
        releasing: Map<string, { exit?: [number, number]; clearOfStation?: boolean }>;
      };
      for (const value of Object.values(priv.crew)) {
        if (value instanceof Map && value.has("chef-line")) {
          const cl = value.get("chef-line") as { root?: { x: number; y: number; yaw: number }; pose?: { x: number; y: number; yaw: number } };
          const clRoot = cl.root ?? cl.pose;
          if (clRoot) { clRoot.x = 12.48155; clRoot.y = 9.55202; clRoot.yaw = 1.64782; }
          const cp = value.get("chef-prep") as { root?: { x: number; y: number; yaw: number }; pose?: { x: number; y: number; yaw: number } };
          const cpRoot = cp?.root ?? cp?.pose;
          if (cpRoot) { cpRoot.x = 10.0219; cpRoot.y = 17.9382; cpRoot.yaw = 2.181; }
        }
      }
      priv.people = priv.crew.frames();
      priv.waiting.set("optimus-01", [13.3894, 7.3462]);
      priv.waiting.set("chef-line", [12.48155, 9.55202]);
      priv.waiting.set("chef-prep", [10.0219, 17.9382]);
      priv.waiting.set("g1-01", [11.6357, 7.1908]);
      priv.waiting.set("quad-arm-01", [7.0008, 0.7644]);
      props.update(b);

      const dt = 1 / hz;
      let packet = controller.snapshot();
      let maxPeerBlockedTicks = 0;
      let peerBlockedRun = 0;
      let released = false;
      for (let tick = 0; tick < hz * 110; tick++) {
        cell.beforeStep(dt, packet);
        packet = controller.step(dt, idleInput);
        cell.afterStep(packet);
        if (tick % hz === 0) cell.advanceCooking();
        if (b.completed.has("lemon-dressing")) {
          const res = contacts.last?.agents.get(id);
          const peerBlocked = Boolean(res && res.fraction < 0.02 && res.contacts.some(c =>
            (c.a.agent === id && c.b.agent === "chef-line") || (c.b.agent === id && c.a.agent === "chef-line")));
          peerBlockedRun = peerBlocked ? peerBlockedRun + 1 : 0;
          maxPeerBlockedTicks = Math.max(maxPeerBlockedTicks, peerBlockedRun);
          if (!priv.releasing.has(id)) released = true;
          if (released && contacts.applianceHeat().steamOn && b.side.steamHeatJ > 0) break;
        }
      }
      expect(b.completed.has("lemon-dressing")).toBe(true);
      expect(released).toBe(true);
      expect(maxPeerBlockedTicks).toBeLessThan(hz);
      expect(contacts.applianceHeat().steamOn).toBe(true);
      expect(b.side.steamHeatJ).toBeGreaterThan(0);
    } finally {
      cell.dispose();
    }
  }, 180_000);
}
