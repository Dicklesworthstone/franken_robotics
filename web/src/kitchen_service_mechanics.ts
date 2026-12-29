/** Run a fixed-clock catering shift with the production fleet, staff rigs, cookware and contact solver. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { parseArgs } from "node:util";
import { Box3, Quaternion, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { MealProps } from "./kitchen/meal_props";
import { rawIngredient } from "./kitchen/produce_load";
import { KitchenMealService, hasPrepHandoff, isMealCrew, isSupplyCrew, mealCrews, mealStations, minestroneIngredients } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { ServingPan } from "./kitchen/serving_pan";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { FRAME_PERIOD_S } from "./kitchen/weighted_camera";
import { fixedControlFor, GRASP_SURFACE_TOLERANCE_M, PAD_GIVE_M } from "./kitchen/meal_grasp_contacts";
import { bodyLinkShapes, poseFromThreeMatrix, solidGap, type ContactPoint, type RestingSupport, type RigidPose, type Vec3 } from "./kitchen/spatial_contacts";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import type { MovingFixtures } from "./kitchen/meal_contacts";
import { addJointTorques, WorldFleet, type FixtureTwinAsset, type StanceSink, type TorqueSink } from "./kitchen/world_fleet";
import { addStance, noSlip, parseFloorZones } from "./kitchen/floor_zones";
import { openDutyLog } from "./kitchen/actuator_duty";
import { worldRobotModels, type ArmDogBody } from "./kitchen/world_models";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import type { KitchenWorldBindings } from "./kitchen/frankensim_world";
import { DelayedWorldPhysics, outsideScalers, packetSafetySample, progressKey, SafetyTally, ShiftDigest, WorldShiftRecorder, type ShiftFloor, type ShiftTorques, type TorqueModels } from "./kitchen/shift_record";
import { bumperContact, type FloorBox, type FloorDisc } from "./kitchen/safety_labels";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { bodyModels, committedBody, floorBoxes } from "./kitchen/posed_clearance";
import { appendFileSync } from "node:fs";
import { factorValue, labourMultiples, parseFactorFile, parsePins, resolveFactors, scaleRobotSpeedCaps, shiftTiming, startJitter } from "./kitchen/shift_factors";
import { setScenarioWalkSpeed } from "./kitchen/kitchen_staff";
import { SeverityCollector } from "./kitchen/severity_collector";
import { writeShiftLine } from "./kitchen/shift_report";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const { values } = parseArgs({
  options: {
    seconds: { type: "string" },
    mode: { type: "string", default: "hybrid" },
    // Replay the public roster's Add Robot action before the first shift tick.
    "extra-arm-dog": { type: "boolean", default: false },
    "extra-optimus": { type: "boolean", default: false },
    clock: { type: "string", default: "service" },
    opening: { type: "string", default: "storage" },
    menu: { type: "string", default: "soup-and-broccoli" },
    job: { type: "string" },
    complete: { type: "boolean", default: false },
    "check-torso-clearance": { type: "boolean", default: false },
    interval: { type: "string", default: "10" },
    // `world`: the G1, Optimus and arm-dog stand and walk in FrankenSim's world (`world_fleet.ts`), as `?physics=world`.
    physics: { type: "string", default: "planar" },
    // Arm-dog world body: `authored` (default, 32 kg) or `spot` (published Boston Dynamics Spot + arm, 40.5 kg).
    "arm-dog": { type: "string", default: "authored" },
    // Optional directory containing a candidate frob_kitchen_world.{js,_bg.wasm} module instead of static/kitchen/world.
    "world-module": { type: "string" },
    // Report per-joint effort, peak, time above rating and energy. Optionally stream the raw actuator traces too.
    "torque-readback": { type: "boolean", default: false },
    "duty-log-dir": { type: "string" },
    drivetrains: { type: "boolean", default: false },
    // Wet and greasy floor in world physics: `shift`, or zones at given frictions, `sink=0.14,dish=0.14`
    // (`kitchen/floor_zones.ts`). The report then carries each robot's slip.
    "floor-zones": { type: "string" },
    // Report each robot's slip, and write every stance as it ends to this JSONL file.
    "stance-log": { type: "string" },
    // World physics read this many ticks late, as through the page's world worker (`shift_record.ts`).
    "read-delay": { type: "string", default: "0" },
    // Add the per-tick state digest and the shift record to the output (always on with world physics).
    record: { type: "boolean", default: false },
    // End the shift with a stall report when the meal has made no progress for this many seconds.
    "stall-s": { type: "string" },
    // End a world shift within a second of its first fall: an ensemble counts members that fell, and a robot lying on
    // the floor makes every later tick many times slower.
    "stop-at-fall": { type: "boolean", default: false },
    // Factor brackets (`kitchen/shift_factors.ts`): each factor nominal, pinned by `--at id=low|high|nominal|<v>`,
    // or drawn within its bracket from the stream keyed by (--seed, factor).
    factors: { type: "string" },
    // A batch pins the bytes it planned, including while a worker waits to start.
    "factor-sha256": { type: "string" },
    seed: { type: "string" },
    at: { type: "string", multiple: true },
    // Write each robot's clearance and time to contact as its catalog disc and as its posed solids, at every camera
    // frame (8 Hz), to this JSONL file (`kitchen/posed_clearance.ts`, frob-kitchen-safety-capsule-clearance-gate-7n1w2).
    "body-models": { type: "string" },
    // Grade every robot-cook near miss with the ISO/TS 15066 transient contact model (`kitchen/severity_collector.ts`).
    severity: { type: "boolean", default: false },
    // Who gives way when a cook and a robot meet: both, by the aisle rules, or always the robot.
    "cook-policy": { type: "string", default: "yield" },
    "prep-preset": { type: "string" },
  },
});
const limit = Number(values.seconds ?? (values.complete ? 14400 : 120)), interval = Number(values.interval);
assert(Number.isFinite(limit) && limit > 0 && Number.isFinite(interval) && interval > 0);
for (const flag of ["job", "world-module", "duty-log-dir", "stance-log", "factors", "body-models"] as const) {
  assert(values[flag] !== "", `--${flag} needs a non-empty value`);
}
assert(!(values.job && values.complete), "Choose a single milestone or the entire menu");
assert(values.physics === "planar" || values.physics === "world", "--physics is planar or world");
assert(values["arm-dog"] === "authored" || values["arm-dog"] === "spot", "--arm-dog is authored or spot");
const armDogBody: ArmDogBody = values["arm-dog"];
assert(armDogBody === "authored" || values.physics === "world", "--arm-dog spot requires --physics world");
assert(values["world-module"] === undefined || values.physics === "world", "--world-module requires --physics world");
assert(!values.drivetrains || (values.physics === "world" && armDogBody === "authored"),
  "--drivetrains requires --physics world and the authored quad-arm model");
assert(values["cook-policy"] === "yield" || values["cook-policy"] === "keep-path", "--cook-policy is yield or keep-path");
assert(!values.severity || values.physics === "world", "--severity needs world physics: the effective masses are the world's");
const readTorques = values["torque-readback"] || values["duty-log-dir"] !== undefined;
assert(!readTorques || values.physics === "world", "--torque-readback and --duty-log-dir require world physics");
const floorZones = values["floor-zones"] === undefined ? [] : parseFloorZones(values["floor-zones"]);
const readSlip = floorZones.length > 0 || values["stance-log"] !== undefined;
assert(!readSlip || values.physics === "world", "--floor-zones and --stance-log require world physics");
assert(values.factors || (values.seed === undefined && !values.at?.length), "--seed and --at need a --factors file");
assert(values.seed === undefined || values.seed.trim() !== "", "--seed is a whole number from 0");
const seed = values.seed === undefined ? null : Number(values.seed);
assert(seed === null || (Number.isSafeInteger(seed) && seed >= 0), "--seed is a whole number from 0");
const factorBytes = values.factors ? await Bun.file(values.factors).bytes() : undefined;
if (values["factor-sha256"] !== undefined) {
  assert(factorBytes, "--factor-sha256 needs a --factors file");
  assert.equal(createHash("sha256").update(factorBytes).digest("hex"), values["factor-sha256"], "factor file changed since planning");
}
const factors = factorBytes
  ? resolveFactors(parseFactorFile(JSON.parse(new TextDecoder().decode(factorBytes))), seed, parsePins(values.at ?? []))
  : undefined;
// A rendered camera interval is integrated in equal steps of at most 1/30 s.
const { readDelay, dt, startOffset, inactive } = shiftTiming(factors, values.physics === "world", values["read-delay"],
  values.clock === "camera" ? FRAME_PERIOD_S / Math.ceil(FRAME_PERIOD_S * 30) : undefined);
const runFactors = factors && { ...factors, inactive };
const stallS = values["stall-s"] === undefined ? Infinity : Number(values["stall-s"]);
if (factors) {
  scaleRobotSpeedCaps(factorValue(factors, "robot-speed-cap", 1));
  if (Object.hasOwn(factors.values, "cook-walk-speed")) setScenarioWalkSpeed(factors.values["cook-walk-speed"]);
}
assert(values["stall-s"] === undefined || (Number.isFinite(stallS) && stallS > 0), "--stall-s must be finite and positive");
assert(!values["stop-at-fall"] || values.physics === "world", "--stop-at-fall needs world physics");
const recording = values.physics === "world" || values.record || values["stall-s"] !== undefined;
assert(isMealCrew(values.mode));
assert(!values["extra-arm-dog"] || values.mode === "hybrid", "--extra-arm-dog requires --mode hybrid");
assert(!values["extra-optimus"] || values.mode === "hybrid", "--extra-optimus requires --mode hybrid");
assert(!(values["extra-arm-dog"] && values["extra-optimus"]), "Choose at most one extra robot flag");
const prepPreset = values["prep-preset"];
if (prepPreset !== undefined) {
  assert(prepPreset === "p05" || prepPreset === "p50" || prepPreset === "p95", "--prep-preset is p05, p50 or p95");
  assert(mealCrews[values.mode].cooks > 0 && !(hasPrepHandoff(values.mode) && values.opening === "pass"),
    "--prep-preset needs a prep cook on shift");
}
const mixed = mealCrews[values.mode].fleet !== "none";
const stockRobots = mixed && mealCrews[values.mode].fleet !== "valves" && mealCrews[values.mode].fleet !== "mobile";
const optimusOnShift = mealCrews[values.mode].fleet === "all" || mealCrews[values.mode].fleet === "pair";
assert(values.clock === "service" || values.clock === "camera");
assert(values.opening === "storage" || values.opening === "pass");
assert(values.menu === "minestrone" || values.menu === "soup-and-broccoli");
const read = (name: string) => Bun.file(new URL("../static/kitchen/" + name, import.meta.url));
const sceneModule = new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href;
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (root: Scene | import("three").Group, manifest: unknown) => MovingFixtures;
  addRichKitchenProps: (root: Scene, width: number, depth: number, ceiling: number) => import("three").Group;
} = await import(sceneModule);
await MeshoptDecoder.ready;
addPack(
  "g1",
  new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()),
  MeshoptDecoder,
);
const loader = new GLTFLoader(), modelBytes = await read("assets/commissary_catering_3200.glb").arrayBuffer();
const model = (await loader.parseAsync(modelBytes, "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
const hardware = await loader.parseAsync(await read("fixtures/equipment_contacts.glb").arrayBuffer(), "");
installEquipmentContacts(model, manifest, hardware.scene);
assert(await initKitchenWasm(), "The mechanics replay needs the production Rust kernel");
thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const twin = await import(new URL("../static/kitchen/twin/frob_kitchen_twin.js", import.meta.url).href);
twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
const cold = await import(new URL("../static/kitchen/twin/frob_kitchen_cold.js", import.meta.url).href);
cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
const potHeat = factors
  ? { burnerPowerScale: factorValue(factors, "burner-power", 1), heatLossScale: factorValue(factors, "pot-heat-loss", 1) }
  : {};
const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin, potHeat), cold), stations = mealStations(manifest.fixtures);
const scene = new Scene();
scene.add(model);
const movers = createKitchenMovers(model, manifest);
scene.add(movers.rack);
const room = manifest.room_shell;
const equipment = addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m);
const contacts = new ServiceContacts(model, movers, equipment, manifest.fixtures);
const cadFleet = new KitchenCadFleet({ armDogBody });
scene.add(cadFleet.group);
const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
if (armDogBody !== "authored") controller.setArmDogBody(armDogBody);
let worldFleet: WorldFleet | undefined;
const torques: ShiftTorques | undefined = readTorques ? {} : undefined;
const torqueModels: TorqueModels | undefined = readTorques ? {} : undefined;
const floor: ShiftFloor | undefined = readSlip ? { zones: floorZones, slip: {} } : undefined;
const duty = values["duty-log-dir"] ? openDutyLog(values["duty-log-dir"]) : undefined;
if (values.physics === "world") {
  const worldDir = values["world-module"]
    ? pathToFileURL(resolve(values["world-module"]) + "/")
    : new URL("../static/kitchen/world/", import.meta.url);
  const bindings = await import(new URL("frob_kitchen_world.js", worldDir).href);
  bindings.initSync({ module: await Bun.file(new URL("frob_kitchen_world_bg.wasm", worldDir)).arrayBuffer() });
  const fixtures: FixtureTwinAsset = await read("world/fixture_twins.json").json();
  // Accumulate on the physical step so rebuilds retain earlier effort and delayed steering never replays a sample.
  const models = worldRobotModels({ armDogBody });
  const onTorque: TorqueSink | undefined = torques && torqueModels && ((world, id, archetype, spanS, joints) => {
    const model = torqueModels[id] ??= { archetype, massKg: models[archetype]?.massKg, jointCount: joints.size };
    if (model.archetype !== archetype || model.jointCount !== joints.size) throw new Error(`Torque model changed for ${id}`);
    model.sampledTicks = (model.sampledTicks ?? 0) + 1;
    const job = batch.assignments.get(id);
    addJointTorques(torques[id] ??= {}, archetype, joints,
      { tick: ticksRun, job: job?.id ?? null, phase: job?.phase ?? null });
    duty?.write(world, id, archetype, spanS, joints);
  });
  const onStance: StanceSink | undefined = floor && ((id, archetype, stance) => {
    addStance(floor.slip[id] ??= noSlip(), stance);
    if (values["stance-log"]) appendFileSync(values["stance-log"], JSON.stringify({ tick: ticksRun, id, archetype, ...stance }) + "\n");
  });
  worldFleet = new WorldFleet(bindings as KitchenWorldBindings, models, fixtures,
    { floorZones, drivetrains: values.drivetrains }, onTorque, onStance);
  controller.useWorldPhysics(readDelay ? new DelayedWorldPhysics(worldFleet, readDelay) : worldFleet);
  controller.armPosture = (id) => cadFleet.workArmAngles(id);
}
const props = await MealProps.load(
  stations,
  async (id) => (await loader.parseAsync(await read("meal/" + id + ".glb").arrayBuffer(), "")).scene,
);
const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
const cell = new MealWorkcell(
  { scene, controller, cadFleet, contacts, manifest, prepPreset, ...(values["cook-policy"] === "keep-path" && { cooksKeepPath: true }) },
  stations,
  rigs,
  lab,
  props,
);
const batch = new KitchenMealService(stations, lab, values.mode, values.menu, values.opening);
if (factors) {
  const labour = labourMultiples(factors);
  batch.scaleLabour(labour.all, labour.perJob);
  props.tareScale = factorValue(factors, "tare", 1);
}
cell.start(values.mode, values.menu, batch);
const extraArmDog = values["extra-arm-dog"] ? cell.addStandbyRobot("quad-arm") : undefined;
const extraOptimus = values["extra-optimus"] ? cell.addStandbyRobot("optimus") : undefined;
// The rinse's full exposure: the wash job's labour seconds (90 s as written).
const washS = batch.jobSeconds("wash");
if (factors) {
  // Each robot starts moved from its staging pose; its staging route still ends where it was.
  const jitter = startJitter(seed ?? 0, factorValue(factors, "start-jitter", 0), controller.robots.map((r) => r.id));
  for (const robot of controller.robots) {
    const [dx, dy] = jitter.get(robot.id) ?? [0, 0];
    if (dx || dy) robot.pose = { ...robot.pose, t: [robot.pose.t[0] + dx, robot.pose.t[1] + dy, robot.pose.t[2]] };
  }
}
// Reproduce this clock without supplying an inferred steering command.
const input = {
  source: "idle",
  frame_seq: 0,
  latency_ms: 0,
  collision_risk: 0,
  steering_rad: 0,
  accel_mps2: 0,
  speed_mps: 0,
};
const scenario = { menu: values.menu, mode: values.mode, mechanicsStepS: dt, factors: runFactors };
let packet = controller.snapshot(),
  reportAt = 0,
  reportedJobs = 0,
  witness: NonNullable<ReturnType<MealWorkcell["snapshot"]>> = cell.snapshot()!,
  witnessed = false;
const checkSteamPan = values.menu === "soup-and-broccoli" && values.opening === "storage" &&
  (values.job === "broccoli-stock" || values.complete);
const steamPan = props.cargo.get("broccoli-stock")!;
const panOrigin = steamPan.getWorldPosition(steamPan.position.clone()), panPosition = panOrigin.clone();
const panTrip = { carrier: "", collectedFromOpenFreezer: false, pickupTick: -1, freezerAngleRad: 0,
  heldTicks: 0, pickupGapM: undefined as number | undefined, travelM: 0, broadsideAtOven: false, sealedHeatJ: 0 };
const checkDressing = values.menu === "soup-and-broccoli" && values.opening === "storage" &&
  (values.job === "lemon-dressing" || values.complete);
const caddyTrip = { carrier: "", heldTicks: 0, travelM: 0, ovenSupport: null as RestingSupport | null };
let sinkPickup: Vec3 | undefined;
const checkProduce = optimusOnShift && values.opening === "storage" &&
  (values.job === "produce" || values.job === "wash" || values.complete);
const produce = props.cargo.get("produce")!;
// Every cold service carries the rinsed tray. Its next trip to the kettle
// cannot establish that both pads held it from the sink to the board.
const checkBoard = values.opening === "storage" &&
  (values.job === "board" || values.job === "soup-water" || values.complete);
const passFood = values.job === "soup-pass" ? "soup" : values.job === "pasta-pass" ? "pasta" : undefined;
const checkRinse = checkBoard || (values.opening === "storage" && values.job === "wash");
const washed = {worker:"",idleTicks:0,wetTicks:0,exposureS:0,peakCompressionM:0,peakAngleRad:0,
  foodRays:0,boardRays:0,supported:false,returned:false};
const produceOrigin = produce.getWorldPosition(new Vector3()), trayPosition = new Vector3(), trayRotation = new Quaternion();
const produceTrip = { carrier: "", opposedAtPickup: false, opposedTicks: 0, heldTicks: 0, maxTiltRad: 0, travelM: 0,
  peakGravityMomentNm: 0, peakContactMomentNm: 0, peakPinchTwistNm: 0, loadedKg: 0,
  maxIndexGapM: -Infinity, maxThumbGapM: -Infinity,
  armFrames: 0, minArmChestGapM: Infinity, minSinkGapM: Infinity,
  waitedBesideTray: false, departureGapM: 0, minRetreatGapM: Infinity,
  clearRetreatM: 0, sinkSupport: undefined as {node?: string; normalZ: number; gapM: number} | undefined };
let produceSetdown: {x: number; y: number} | undefined;
const sinkFixture = "fx_" + stations.sink.fixture.replaceAll("-", "_");
// Read the CAD nodes after the service has committed FK. A dropped self-contact event must not
// make an intersecting arm pass this check. The white chest and upper-arm casings are shape 0.
function armChestClearance(id: string) {
  const rig = cadFleet.visuals.get(id)!;
  const chest = rig.posed.find(p => p.link.name === "waist.pitch")!;
  const shell = bodyLinkShapes(chest.link)[0]!;
  const arms = rig.posed.filter(p => /^(left|right)\.(shoulder\.roll|elbow|forearm\.roll|wrist\.|hand\.)/.test(p.link.name))
    .map(({node, link}) => {
      const shapes = bodyLinkShapes(link);
      return {name: link.name, node, shapes: link.name.endsWith(".shoulder.roll") ? shapes.slice(0, 1) : shapes};
    });
  for (const side of ["left", "right"]) for (const part of ["shoulder.roll", "elbow", "forearm.roll", "wrist.yaw", "hand.index.mcp"]) {
    assert(arms.some(a => a.name === side + "." + part && a.shapes.length), `Missing ${side} ${part} CAD`);
  }
  return () => {
    rig.modelRoot.updateWorldMatrix(true, true);
    const torso = poseFromThreeMatrix(chest.node.matrixWorld);
    let min = Infinity;
    for (const {node, shapes} of arms) {
      const limb = poseFromThreeMatrix(node.matrixWorld);
      for (const shape of shapes) min = Math.min(min, solidGap(shape, limb, shell, torso).gap);
    }
    return min;
  };
}
const readArmClearances = new Map<string, ReturnType<typeof armChestClearance>>();
const boardTrip = {worker: "", loadedKg: 0, opposedAtSink: false, carriedTicks: 0, opposedTicks: 0, travelM: 0, departureGapM: 0,
  minKnifeGapM: Infinity, minKnifeStandGapM: Infinity, peakPadCompressionM: 0,
  cook: null as null | {preset: string; torsoTicks: number; minTorsoGapM: number},
  support: null as RestingSupport | null};
let sinkSource: Vector3 | undefined;
const checkTrayRelease = values.opening === "storage" && (values.job === "load-veg" || values.complete);
const dicedTrip = { worker: "", heldTicks: 0, opposedTicks: 0, peakPadCompressionM: 0,
  firstMiss: null as { atS: number; phase: string } | null,
  support: null as RestingSupport | null };
const checkEmptyReturn = values.opening === "storage" && (values.job === "return-veg-tray" || values.complete);
const emptyReturn = { worker: "", heldTicks: 0, travelM: 0, pathLengthM: 0, maxStepM: 0, kg: 0, minBodyGapM: .20,
  origin: undefined as Vector3 | undefined, rack: null as RestingSupport | null,
  drainboard: null as RestingSupport | null, handClear: false };
let previousReturnPosition: Vector3 | undefined;
const stockTrips = ([
  { job: "beans", prop: "beans", station: "soup" },
  { job: "dry", prop: "dry-pasta", station: "pasta" },
  { job: "produce", prop: "produce", station: "sink" },
] as const).filter(p => values.opening === "storage" && (p.job !== "produce" || !optimusOnShift) &&
  (values.job === p.job || values.complete)).map(p => ({
  ...p, start: props.cargo.get(p.prop)!.getWorldPosition(new Vector3()),
  worker: "", heldTicks: 0, opposedTicks: undefined as number | undefined, handClear: false, pickupGapM: Infinity, travelM: 0, neighborContacts: 0,
  cabinetClearanceM: undefined as number | undefined,
  coolerOpenAtPickup: undefined as boolean | undefined,
  support: undefined as {node: string | undefined; normalZ: number; gapM: number} | undefined,
}));
const humanProduce = stockTrips.find(trip => trip.job === "produce");
if (!stockRobots && stockTrips.some(trip => trip.job === "dry")) {
  assert(contacts.world.fixtureSolids("fx_holding_cab_1").some(part => part.node === "holding cabinet right insulated wall"),
    "The dry route needs the fitted steel cabinet wall that originally stopped the tray");
}
const controls = (["board-setup", "water", "wash"] as const)
  .filter(job => job !== "wash" || !optimusOnShift)
  .filter(job => values.opening === "storage" && (values.job === job || values.complete))
  .map(job => ({job, prop:fixedControlFor(job)!, worker:"", workTicks:0, clearTicks:0, workS:0, deepestM:0, waterKg:0, released:false}));
const pastaRange = controller.map.static_aabbs.find(b => b.id === stations.pasta.fixture)!;
const pastaRangeId = "fx_" + stations.pasta.fixture.replaceAll("-", "_");
const panBounds = new Box3(), rangeSearchM = .12;
const trips = (["pasta", "soup"] as const)
  .filter((food) => values.opening === "storage" && (values.job === food + "-pass" || values.complete))
  .map((food) => ({
    food,
    pan: food === "soup" ? "soup-pan" as const : "pasta-pan" as const,
    first: undefined as Vector3 | undefined,
    carrier: "",
    heldTicks: 0,
    travelM: 0,
    maxTiltRad: 0,
    loadedKg: 0,
    riseAtRangeM: 0,
    range: food === "pasta" ? {overlapFrames: 0, steelFrames: 0, movingFrames: 0, cleared: false,
      minGapM: rangeSearchM, minMovingGapM: rangeSearchM, firstStepGapM: undefined as number | undefined} : undefined,
    pickupChassis: undefined as Vector3 | undefined,
    gripToPan: undefined as Quaternion | undefined,
    maxGripFrameErrorRad: 0,
    opposedAtPickup: false,
    support: undefined as { node?: string; normalZ: number; gapM: number } | undefined,
  }));
const deliveredAt = "fx_" + stations.pass.fixture.replaceAll("-", "_");
const carriedPosition = new Vector3();
const soupCapacity = new ServingPan(props.cargo.get("soup-pan")!);
const soupAttitude = new Quaternion();
let minSoupFreeboardKg: number | undefined;
let maxSoupGripErrorM = 0;
let parkedPasta: RigidPose | undefined;
// A stocked pass has no depositing worker in this run.
let pastaPassClear = values.opening === "pass";
const wristPosition = new Vector3(), wristRotation = new Quaternion(), gripToPan = new Quaternion();
let trayStance: { x: number; y: number } | undefined;
let trayReleaseM: number | undefined;
// A tray-transfer replay needs the preceding valve stroke as well. The
// final closed valve alone cannot show how long G1 held the metering band.
const checkValve = values.job === "soup-water" ||
  (values.mode === "hybrid" && values.opening === "storage" && values.job === "load-veg");
const g1Fill = values.mode === "hybrid" && checkValve
  ? { firstWetS: Infinity, lastWetS: -Infinity, meteringBandS: 0 }
  : undefined;
interface StaffBalanceAudit {
  preset: string;
  samples: number;
  comOutsideFrames: number;
  firstComOutside?: {
    t: number;
    phase: string;
    root: { x: number; y: number; yaw: number };
    torsoFlexDeg: number;
    carriedKg: number;
    stance: string;
  };
  romViolationFrames: number;
  maxFootSkateM: number;
  maxStanceZErrM: number;
  maxTorsoFlexDeg: number;
  heldVesselFrames: number;
  minHeldVesselTorsoGapM: number | null;
  heldProps: Record<string, {
    heldTicks: number;
    overlappingTicks: number;
    closest: {
      gapM: number; atS: number; job: string | null;
      torsoLink: string; torsoShape: number; propLink: string | null; propShape: number;
    } | null;
  }>;
}
const penetrationToleranceM = 1e-6;
const staffBalance = new Map<string, StaffBalanceAudit>();
// The shift record (`--record`, `--stall-s`, world physics): a digest of every tick's state and, in world physics,
// every fall, the world's failures and how often bodies outside the world cut a world robot's motion short.
const digest = recording ? new ShiftDigest() : undefined;
const recorder = worldFleet ? new WorldShiftRecorder(worldFleet) : undefined;
const severity = values.severity ? new SeverityCollector(contacts.world, (id, link, p, u) => worldFleet!.effectiveMass(id, link, p, u)) : undefined;
const safety = new SafetyTally();
/** A cook's floor footprint for the robots' clearance and time to contact [m]. */
const STAFF_DISC_M = 0.25;
let ticksRun = 0, lastResolution: unknown, progressSeen = "", progressAt = 0, shiftReported = false;
let stall: { tick: number; t: number; sinceS: number; fallen: string[];
  assignments: { worker: string; job: string; phase: string; progress: number; fallen: boolean }[] } | null = null;
function recordTick(tick: number) {
  ticksRun = tick + 1;
  const d = digest!;
  d.num(tick);
  d.num(batch.elapsedS);
  for (const r of packet.robots) {
    d.text(r.id);
    d.num(r.pose_blender_m.x); d.num(r.pose_blender_m.y); d.num(r.pose_blender_m.z); d.num(r.pose_blender_m.yaw);
  }
  for (const [worker, a] of batch.assignments) { d.text(worker); d.text(a.id); d.text(a.phase); d.num(a.progress); }
  for (const [id, lot] of Object.entries(batch.lots)) { d.text(id); d.value(lot.holder); d.text(lot.at); d.num(lot.kg); }
  for (const f of cell.acceptedStaff) { d.text(f.staff_id); d.num(f.root.x); d.num(f.root.y); d.num(f.root.yaw); }
  const resolution = contacts.last;
  for (const [id, a] of resolution?.agents ?? []) { d.text(id); d.num(a.fraction); }
  // Once for each resolution of the scene's contacts (a tick without one accepted no motion).
  const fresh = resolution !== undefined && resolution !== null && resolution !== lastResolution;
  lastResolution = resolution;
  if (fresh) safety.observeContacts(resolution.contacts.length);
  // Use the undelayed world bumper even when the robot steers on older readings.
  const boxes: FloorBox[] = packet.obstacles_active.filter((o) => o.min_m[2] < 1.0)
    .map((o) => ({ id: o.id, min: [o.min_m[0], o.min_m[1]], max: [o.max_m[0], o.max_m[1]] }));
  const people: FloorDisc[] = cell.acceptedStaff.map((f) => ({ id: f.staff_id, x: f.root.x, y: f.root.y, r: STAFF_DISC_M, vx: 0, vy: 0 }));
  const archetype = new Map(packet.robots.map((r) => [r.id, r.archetype_id]));
  const radius = (id: string) => ARCHETYPE_CATALOG[archetype.get(id)!]?.collision_radius_m ?? 0.3;
  const over = fresh ? severity?.observe(batch.elapsedS, dt, packet.robots.filter((r) => worldFleet!.has(r.id))
    .map((r) => ({ id: r.id, archetype: r.archetype_id })), cell.acceptedStaff) : undefined;
  safety.observe(dt, packet.robots.map((r) => {
    const bumper = worldFleet?.has(r.id) ? worldFleet.read(r.id)?.bumper : undefined;
    // The idle turn happens between job milestones. A pose report every
    // minute can miss the entire impact, especially the first hind step.
    if (worldFleet && r.archetype_id === "quad-arm" && !batch.assignments.has(r.id) &&
        batch.history.findLast(job => job.worker === r.id)?.id === "dry") {
      if (!bumper) throw new Error(`Missing world bumper at tick ${tick}, ${r.id}`);
      if (bumper.with === "static" && bumperContact(bumper.forceN, bumper.with)) {
        assert.fail(`Post-dry idle fixture strike at tick ${tick}, ${r.id}: ${JSON.stringify(bumper)}`);
      }
    }
    return { id: r.id, ...packetSafetySample(batch.elapsedS, r, packet.robots, radius, boxes, people, bumper),
      ...(over?.has(r.id) && { pfl_exceed: over.get(r.id)! }) };
  }));
  if (!recorder || !worldFleet) return;
  for (const fall of recorder.observe(tick, batch.elapsedS, packet.robots, (id) => batch.assignments.get(id)?.id ?? null, d)) {
    process.stdout.write(JSON.stringify({ fall }) + "\n");
  }
  if (!fresh) return;
  const holders = new Map<string, string>(), staff = new Set(cell.acceptedStaff.map((f) => f.staff_id));
  for (const [id, a] of resolution.agents) for (const prop of Object.keys(a.carried)) holders.set(prop, id);
  const outside = (agent: string) => {
    const owner = holders.get(agent) ?? agent;
    return staff.has(owner) || packet.robots.some((r) => r.id === owner && !worldFleet!.has(owner)) ? owner : null;
  };
  for (const r of packet.robots) {
    const a = worldFleet.has(r.id) ? resolution.agents.get(r.id) : undefined;
    if (a) recorder.tallyAcceptance(r.id, a.fraction, outsideScalers(r.id, a.fraction, a.contacts, outside));
  }
}
let bodyModelFrame = -1;
/** Both body models of every robot at each camera frame instant of the meal clock. */
function logBodyModels(tick: number) {
  const frame = Math.floor(batch.elapsedS / FRAME_PERIOD_S + 1e-9);
  if (frame === bodyModelFrame) return;
  bodyModelFrame = frame;
  const resolution = contacts.last, room = controller.map;
  const people = cell.acceptedStaff.map((f) => ({ id: f.staff_id, x: f.root.x, y: f.root.y, r: STAFF_DISC_M, vx: 0, vy: 0 }));
  const lines: string[] = [];
  for (const r of packet.robots) {
    const spec = ARCHETYPE_CATALOG[r.archetype_id]!, carried = Object.keys(resolution?.agents.get(r.id)?.carried ?? {});
    const boxes = floorBoxes(packet.obstacles_active, room, spec.height_m, packet.moving_fixtures !== undefined);
    const moving = packet.moving_fixtures ? { fixtures: packet.moving_fixtures, heightM: spec.height_m, dt } : undefined;
    lines.push(JSON.stringify({ scenario: "service", physics: values.physics, menu: values.menu, mode: values.mode, tick,
      t: batch.elapsedS, frame, id: r.id, archetype: r.archetype_id, job: batch.assignments.get(r.id)?.id ?? null,
      carried, ...bodyModels(r, packet.robots, boxes, people, committedBody(contacts.world, r.id, carried), moving) }));
  }
  if (lines.length) appendFileSync(values["body-models"]!, lines.join("\n") + "\n");
}
/** The floor's report at the end of the shift, the stances it cut short included. */
function endFloor() {
  worldFleet?.endStances();
  return floor;
}
function driveRecord() {
  return values.drivetrains ? { drivetrains: {
    mapping: "assumed generic classes, paired G1 ankles", includesPlacement: true, substepS: worldFleet!.substepS,
    wallS: (performance.now() - shiftStart) / 1000, robots: worldFleet!.motorDuty(),
  } } : {};
}
function shiftRecord() {
  return { physics: values.physics, readDelayTicks: readDelay, ticks: ticksRun, digest: digest!.hex(), stall,
    ...driveRecord(),
    safety: safety.report(), world: recorder?.report(torques, endFloor(), torqueModels),
    ...(values["stop-at-fall"] && { stoppedAtFall: recorder!.falls.length > 0 }),
    ...(severity && { severity: { cookPolicy: values["cook-policy"], ...severity.report() } }) };
}
const shiftStart = performance.now();
if (recording) {
  // A failed physical check ends the shift; report where, with everything recorded up to it.
  process.on("uncaughtException", (error) => {
    // After the final receipt, a failure is one of the end-of-shift checks.
    process.exitCode = 1;
    void duty?.finish().catch(e => console.error(e));
    const receipt = JSON.stringify({ aborted: { tick: ticksRun, t: batch.elapsedS, finalChecks: shiftReported,
      error: String((error as Error)?.message ?? error) },
      // The last periodic sample can predate the failing job. Read the
      // scheduler directly without running the failed contact step again.
      assignments: shiftReported ? undefined : Array.from(batch.assignments.values(),
        ({id, worker, phase, station, progress}) => ({id, worker, phase, station, progress})),
      ...(values.drivetrains && !shiftReported && { completedBeforeAbort: batch.history,
        portions: { soup: batch.portionsServed("soup"), pasta: batch.portionsServed("pasta"),
          broccoli: batch.portionsServed("broccoli") } }),
      ...scenario, ...shiftRecord() });
    process.stdout.write(receipt + "\n", (writeError) => {
      if (writeError) console.error(writeError);
      console.error(error);
    });
  });
}
for (let tick = 0; tick < Math.ceil(limit / dt); tick++) {
  const working = controls.flatMap(control => {
    if (control.released) return [];
    const job = [...batch.assignments.values()].find(a => a.id === control.job);
    return job ? [{control, job, prior:job.progress, water:batch.pastaKettle.waterKg, drawn:batch.pastaFill?.drawnKg ?? 0,
      received:batch.pastaFill?.receivedKg ?? 0,
      touch:control.job === "water" && cadFleet.visuals.has(job.worker)
        ? props.pastaFiller.robotTouch(job.worker, cadFleet, contacts.grasp.pastaPalmContact(job.worker))
        : contacts.grasp.staffControlContact(job.worker, control.prop)}] : [];
  });
  const frozen = batch.lots["broccoli-stock"];
  const collectingFrozen = checkSteamPan && !panTrip.carrier && frozen.at === "freezer" && !frozen.holder &&
    [...batch.assignments.values()].some(a => a.id === "broccoli-stock" && a.phase === "collect");
  const opening = collectingFrozen ? contacts.applianceDoors().freezer : null;
  const clearsDoor = opening !== null && opening > 0 && contacts.canCollect("freezer", steamPan);
  const collectingHumanProduce = Boolean(humanProduce && humanProduce.coolerOpenAtPickup === undefined &&
    batch.lots.produce.at === "cooler" && !batch.lots.produce.holder);
  const coolerOpening = collectingHumanProduce ? contacts.applianceDoors().cooler : null;
  const clearsCooler = coolerOpening !== null && coolerOpening > 0 && contacts.canCollect("cooler", produce);
  const boardReach = checkBoard && !sinkSource && [...batch.assignments.values()].find(
    a => a.id === "board" && a.phase === "collect" && a.station === "sink" && cadFleet.visuals.has(a.worker));
  const wash = checkRinse && [...batch.assignments.values()].find(a=>a.id==="wash");
  const priorWash = wash ? wash.progress : 0;
  const robotWashing = wash && cadFleet.visuals.has(wash.worker);
  const applied: ContactPoint | undefined = wash ? robotWashing ? contacts.grasp.robotRinseContact(wash.worker) :
    contacts.grasp.staffControlContact(wash.worker,"rinse-sprayer") : undefined;
  const rinseFraction = wash ? props.rinse.flowFraction : 0;
  const rinseDocked: boolean = Boolean(wash && (robotWashing
    ? controller.isTaskDocked(wash.worker) && packet.robots.some(r=>r.id===wash.worker && r.archetype_id==="optimus")
    : cell.snapshot()?.people.some(p=>p.id===wash.worker && p.phase==="working")));
  cell.beforeStep(dt, packet);
  const trayHolder = checkTrayRelease && batch.lots.produce.holder;
  if (trayHolder && batch.assignments.get(trayHolder)?.id === "load-veg") dicedTrip.worker = trayHolder;
  if (checkBoard && !sinkSource && batch.completed.has("wash") && batch.lots.produce.holder) {
    const worker = batch.lots.produce.holder;
    assert.equal(batch.assignments.get(worker)?.id, "board", "The first carry after washing must take the tray to the board");
    // Only the board milestone requires Optimus when present. A later
    // milestone also measures the full carry if a cook took the pickup.
    const cook = cell.snapshot()?.people.find(p => p.id === worker);
    if (!optimusOnShift || (values.job !== "board" && cook)) {
      assert(cook && cook.preset === (worker === "chef-line" ? "p95" : prepPreset ?? "p50"));
      boardTrip.cook = {preset: cook.preset, torsoTicks: 0, minTorsoGapM: Infinity};
    } else {
      assert(packet.robots.some(r => r.id === worker && r.archetype_id === "optimus"),
        `Expected Optimus to pick up the washed tray, got ${worker} after tick ${packet.tick}: ` +
        JSON.stringify({digest: digest?.hex(), falls: recorder?.falls, byRobot: safety.byRobot}));
    }
    assert(contacts.world.restingSupport("produce", null, "fx_" + stations.sink.fixture.replaceAll("-", "_"), .002, .88));
    boardTrip.worker = worker;
    const load = props.loadFor(batch, worker);
    assert(load && load.kg > 0, "Missing washed tray load at the sink");
    boardTrip.loadedKg = load.kg;
    boardTrip.opposedAtSink = contacts.grasp.opposedPinch(worker, "produce", cadFleet);
    assert(boardTrip.opposedAtSink, "Both original fingers must take the washed tray before it leaves the sink");
    sinkSource = produce.getWorldPosition(new Vector3());
  }
  if (wash) {
    washed.worker=wash.worker;
    const work=wash.progress-priorWash;
    if (!applied || rinseFraction===0) {
      assert(Math.abs(work)<1e-9,"Rinsing advanced without an applied fingertip or an open valve");
      washed.idleTicks++;
    }
    if (work>1e-9) {
      assert(applied && rinseDocked);
      assert(applied.gap_m<0 && applied.gap_m>=-PAD_GIVE_M-1e-6 && applied.normal[2]<0);
      assert(contacts.grasp.handleOf("rinse-sprayer").includes(applied.b.shape));
      assert(props.rinse.spray.visible && batch.rinseValveOpen && batch.washingProduce);
      assert(Math.abs(work-Math.min(dt*props.rinseCoverage()*rinseFraction,washS-priorWash))<1e-8);
      washed.wetTicks++;washed.exposureS+=work;
      washed.peakCompressionM=Math.max(washed.peakCompressionM,-applied.gap_m);
      washed.peakAngleRad=Math.max(washed.peakAngleRad,props.rinse.angle);
      assert(!batch.lots.produce.holder && batch.lots.produce.at==="sink");
      assert(contacts.world.restingSupport("produce",null,sinkFixture,.002,.88),"The steel drainboard must support the food being rinsed");
      if (!washed.supported) {
        const raw=produce.getObjectByName("carrot-on-board")!.parent!,streams=props.rinse.spray.children.slice(0,7);
        assert.equal(streams.length,7);
        for (const jet of streams) {
          const a=jet.localToWorld(new Vector3(0,-.5,0)),b=jet.localToWorld(new Vector3(0,.5,0));
          const ray=new Raycaster(a,b.clone().sub(a).normalize(),0,a.distanceTo(b)+1e-6);ray.layers.enableAll();
          const hit=ray.intersectObject(raw,true)[0];
          assert(hit && b.distanceTo(hit.point)<1e-6,"A visible jet must stop at its first measured hit");
          const face=hit.object;
          if (face.name==="prep-board-insert") washed.boardRays++;
          else {
            assert(rawIngredient(face), `Jet struck ${face.name || "unlabelled tray steel"} instead of produce or the insert`);
            washed.foodRays++;
          }
        }
        washed.supported=true;
      }
    }
  }
  if (checkSteamPan && frozen.holder && !panTrip.carrier) {
    // At the next whole-second report the pan may already be outside the jamb.
    // Check the accepted door and original shelf pose immediately before ownership changed.
    assert(collectingFrozen && opening !== null && clearsDoor, "The freezer must clear the frozen pan on its pickup tick");
    panTrip.carrier = frozen.holder;
    panTrip.collectedFromOpenFreezer = true;
    panTrip.pickupTick = tick;
    panTrip.freezerAngleRad = opening;
  }
  if (humanProduce && collectingHumanProduce && batch.lots.produce.holder) humanProduce.coolerOpenAtPickup = clearsCooler;
  for (const {control, job, prior, water, drawn, received, touch} of working) {
    control.worker = job.worker;
    const worked = job.progress - prior;
    if (control.job === "water") {
      const fill = batch.pastaFill!;
      const entered = fill.receivedKg - received;
      assert(Math.abs((batch.pastaKettle.waterKg - water) - entered) < 1e-8, "Only this tick's measured rim crossing enters the 8 qt kettle");
      if (fill.drawnKg > drawn) assert(touch && fill.flowKgS > 0 && fill.valveTravelM > 0);
      if (!touch) assert.equal(fill.drawnKg, drawn);
      control.waterKg += entered;
    }
    if (!touch) {
      assert.equal(worked, 0, control.prop + " must remain idle without contact from the working pad");
      if (control.job === "water") assert(!batch.fillingWater, "The pot filler opened without physical finger contact");
      if (control.job === "wash") assert(!batch.rinseValveOpen, "The sprayer opened without contact on its paddle");
      control.clearTicks++;
    } else if (worked > 0) {
      assert(touch.gap_m < 0 && touch.gap_m >= -PAD_GIVE_M - 1e-6);
      control.workTicks++;
      control.workS += worked;
      control.deepestM = Math.min(control.deepestM, touch.gap_m);
      if (control.job === "wash") {
        assert(batch.rinseValveOpen && batch.washingProduce && props.rinse.trigger.rotation.z < 0);
        assert(props.rinseCoverage() > 0, "The working spray must intersect the raw tray");
      }
      if (control.job === "water") {
        assert(batch.fillingWater && batch.pastaFill!.drawnKg > drawn);
      }
    }
  }
  packet = controller.step(dt, input);
  cell.afterStep(packet);
  if (dicedTrip.worker && !dicedTrip.support) {
    if (contacts.last?.agents.get(dicedTrip.worker)?.carried.produce) {
      dicedTrip.heldTicks++;
      const pads = contacts.grasp.pinchWitnesses(dicedTrip.worker, "produce", cadFleet, GRASP_SURFACE_TOLERANCE_M);
      if (pads) {
        dicedTrip.opposedTicks++;
        dicedTrip.peakPadCompressionM = Math.max(dicedTrip.peakPadCompressionM, -pads.index.gap_m, -pads.thumb.gap_m);
      } else if (!dicedTrip.firstMiss) {
        dicedTrip.firstMiss = { atS: batch.elapsedS, phase: props.vegetablePour.plan("cook").phase };
      }
    } else if (batch.completed.has("load-veg") && !batch.lots.produce.holder) {
      dicedTrip.support = contacts.world.restingSupport("produce", null, "vessel:soup-tipping-rest", .002, .88);
    }
  }
  if (digest) recordTick(tick);
  if (values["body-models"]) logBodyModels(tick);
  for (const f of cell.acceptedStaff) {
    let rec = staffBalance.get(f.staff_id);
    if (!rec) {
      rec = {
        preset: f.preset,
        samples: 0,
        comOutsideFrames: 0,
        romViolationFrames: 0,
        maxFootSkateM: 0,
        maxStanceZErrM: 0,
        maxTorsoFlexDeg: 0,
        heldVesselFrames: 0,
        minHeldVesselTorsoGapM: null,
        heldProps: Object.create(null),
      };
      staffBalance.set(f.staff_id, rec);
    }
    rec.samples++;
    if (!f.audit.com_inside_support) {
      rec.comOutsideFrames++;
      rec.firstComOutside ??= {
        t: batch.elapsedS,
        phase: f.phase,
        root: { ...f.root },
        torsoFlexDeg: f.audit.joint_angles_deg.torso_flex,
        carriedKg: f.carried?.mass_kg ?? props.loadFor(batch, f.staff_id)?.kg ?? 0,
        stance: f.audit.stance,
      };
    }
    if (f.audit.rom_violations.length > 0) rec.romViolationFrames++;
    rec.maxFootSkateM = Math.max(rec.maxFootSkateM, f.audit.stance_skate_m);
    rec.maxStanceZErrM = Math.max(rec.maxStanceZErrM, f.audit.stance_z_err_m);
    rec.maxTorsoFlexDeg = Math.max(rec.maxTorsoFlexDeg, Math.abs(f.audit.joint_angles_deg.torso_flex));
    const heldProps = Object.keys(contacts.last?.agents.get(f.staff_id)?.carried ?? {});
    if (heldProps.length > 0) {
      rec.heldVesselFrames++;
      for (const propId of heldProps) {
        const prop = rec.heldProps[propId] ??= { heldTicks: 0, overlappingTicks: 0, closest: null };
        prop.heldTicks++;
        let torsoGapM = Infinity;
        let overlapping = false;
        for (const link of ["torso_upper", "torso_lower"] as const) {
          for (const g of contacts.world.gapsBetween({ agent: f.staff_id, link }, { agent: propId }, 1.5)) {
            torsoGapM = Math.min(torsoGapM, g.gap_m);
            if (!prop.closest || g.gap_m < prop.closest.gapM) {
              prop.closest = { gapM: g.gap_m, atS: batch.elapsedS, job: batch.assignments.get(f.staff_id)?.id ?? null,
                torsoLink: link, torsoShape: g.a.shape, propLink: g.b.link ?? null, propShape: g.b.shape };
            }
            if (g.gap_m < -penetrationToleranceM) overlapping = true;
            rec.minHeldVesselTorsoGapM = rec.minHeldVesselTorsoGapM === null
              ? g.gap_m
              : Math.min(rec.minHeldVesselTorsoGapM, g.gap_m);
          }
        }
        if (overlapping) prop.overlappingTicks++;
        // The same cook can carry this tray three times. The earlier cooler
        // pickup must not supply the torso reading for the washed tray.
        if (boardTrip.cook && !boardTrip.support && f.staff_id === boardTrip.worker &&
            propId === "produce" && Number.isFinite(torsoGapM)) {
          boardTrip.cook.torsoTicks++;
          boardTrip.cook.minTorsoGapM = Math.min(boardTrip.cook.minTorsoGapM, torsoGapM);
        }
      }
    }
  }
  if (checkEmptyReturn && batch.completed.has("load-veg") && !emptyReturn.handClear) {
    const lot = batch.lots.produce;
    if (!lot.holder && lot.at === "soup" && !emptyReturn.rack) {
      emptyReturn.rack = contacts.world.restingSupport("produce", null, "vessel:soup-tipping-rest", .002, .88);
      if (emptyReturn.rack) emptyReturn.origin = produce.getWorldPosition(new Vector3());
    }
    if (lot.holder && batch.assignments.get(lot.holder)?.id === "return-veg-tray" &&
        contacts.last?.agents.get(lot.holder)?.carried.produce) {
      assert(emptyReturn.origin, "The dirty pan must first be supported by its range rack");
      assert.equal(lot.kg, 0, "The return trip must leave all diced vegetables in the kettle");
      const load = props.loadFor(batch, lot.holder);
      assert(load && load.kg > 0, "The empty steel pan and cutting insert still weigh on the cook");
      emptyReturn.worker = lot.holder;
      emptyReturn.kg = load.kg;
      produce.getWorldPosition(trayPosition);
      const stepM = (previousReturnPosition ?? emptyReturn.origin).distanceTo(trayPosition);
      emptyReturn.pathLengthM += stepM;
      emptyReturn.maxStepM = Math.max(emptyReturn.maxStepM, stepM);
      (previousReturnPosition ??= new Vector3()).copy(trayPosition);
      emptyReturn.travelM = Math.max(emptyReturn.travelM, emptyReturn.origin.distanceTo(trayPosition));
      for (const link of ["torso_upper", "torso_lower", "forearm_R", "forearm_L"]) {
        for (const gap of contacts.world.gapsBetween({agent:lot.holder,link}, {agent:"produce"}, .20)) {
          emptyReturn.minBodyGapM = Math.min(emptyReturn.minBodyGapM, gap.gap_m);
        }
      }
      assert(emptyReturn.minBodyGapM >= -1e-6, "The upright GN entered the cook while it was being returned");
      emptyReturn.heldTicks++;
    }
    if (emptyReturn.heldTicks && !lot.holder && lot.at === "dish-return") {
      const sink = "fx_" + stations["dish-return"].fixture.replaceAll("-", "_");
      emptyReturn.drainboard = contacts.world.restingSupport("produce", null, sink, .002, .88);
      emptyReturn.handClear = Boolean(emptyReturn.drainboard &&
        !contacts.world.gapsBetween({agent:emptyReturn.worker}, {agent:"produce"}, .012).length);
    }
  }
  // The deposit precedes the first backward step. Watch the actual carrier
  // on every physics tick, including the tick that clears the pass. Steering
  // may use delayed packets, but the live bumper cannot miss a short impact.
  const pasta = batch.lots["pasta-pan"];
  if (worldFleet && !pastaPassClear && batch.completed.has("pasta-pass") &&
      pasta.at === "pass" && pasta.holder === null) {
    const carrier = batch.history.find(job => job.id === "pasta-pass")?.worker;
    assert(carrier, "A deposited pasta pan must have a recorded carrier");
    if (worldFleet.has(carrier)) {
      const hit = worldFleet.read(carrier)?.bumper;
      if (!hit) throw new Error(`Missing world bumper at tick ${packet.tick}, ${carrier}`);
      if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
        assert.fail(`Pasta pass withdrawal fixture strike at tick ${packet.tick}, ${carrier}: ${JSON.stringify(hit)}`);
      }
    }
    pastaPassClear = cell.snapshot()?.passPanClear.pasta === true;
  }
  // The board milestone ends after withdrawal. Watch the real bumper
  // through unloading and the first steps back, even between pose reports.
  const rinsing = washed.worker && !washed.returned && cadFleet.visuals.has(washed.worker);
  const delivering: boolean = values.job === "board" && sinkSource !== undefined && !boardTrip.cook;
  const worker: string | undefined = delivering ? boardTrip.worker : rinsing ? washed.worker : boardReach ? boardReach.worker : undefined;
  if (worker && worldFleet) {
    const hit = worldFleet.read(worker)?.bumper;
    if (!hit) throw new Error(`Missing world bumper at tick ${packet.tick}, ${worker}`);
    if (hit.with === "static" && bumperContact(hit.forceN, hit.with)) {
      const phase = delivering ? "Board delivery" : rinsing ? "Rinse" : "Board pickup";
      assert.fail(`${phase} fixture strike at tick ${packet.tick}, ${worker}: ${JSON.stringify(hit)}`);
    }
  }
  if (rinsing) {
    // The articulated base can move a hand after a rejected arm proposal.
    // Check the accepted pose through approach, pressure and withdrawal.
    const hand = {agent: washed.worker};
    for (const solid of [{fixture: sinkFixture}, {agent: "produce"}, {agent: "rinse-supply"}]) {
      for (const c of contacts.world.gapsBetween(hand, solid, 0)) {
        assert(c.gap_m >= -GRASP_SURFACE_TOLERANCE_M,
          `Rinse collision at tick ${packet.tick}, ${c.a.link} with ${c.b.fixture ?? c.b.agent}, gap ${c.gap_m} m`);
      }
    }
  }
  if (checkProduce && (!produceTrip.sinkSupport || values.job === "wash" && !washed.returned)) {
    const activeId = produceTrip.carrier || [...batch.assignments.values()].find(a => a.id === "produce" || a.id === "wash")?.worker;
    const carrier = packet.robots.find(r => r.archetype_id === "optimus" && (!activeId || r.id === activeId))
      ?? packet.robots.find(r => r.archetype_id === "optimus");
    // Lying fallen in world physics, Optimus is posed by the world, not its task: its rendered arm is not checked
    // (the fall itself is recorded; the run goes on to record any later fall or a stall).
    if (carrier && recorder?.fallen.includes(carrier.id)) recorder.suspendCheck("optimus-arm-chest");
    else if (carrier) {
      let readArm = readArmClearances.get(carrier.id);
      if (!readArm) {
        readArm = armChestClearance(carrier.id);
        readArmClearances.set(carrier.id, readArm);
      }
      const gapM = readArm();
      assert(gapM >= -1e-6, `Optimus arm entered its chest at tick ${packet.tick}, gap ${gapM} m`);
      produceTrip.armFrames++;
      produceTrip.minArmChestGapM = Math.min(produceTrip.minArmChestGapM, gapM);
    }
  }
  if (g1Fill && batch.assignments.get("g1-01")?.id === "soup-water") {
    const water = props.soupAdditions.snapshot().firstWater;
    if (water.flowKgS > 0) {
      g1Fill.firstWetS = Math.min(g1Fill.firstWetS, batch.elapsedS - dt);
      g1Fill.lastWetS = batch.elapsedS;
      if (Math.abs(water.valveTravelM - 0.0015) <= 0.0002) g1Fill.meteringBandS += dt;
    }
  }
  if (sinkSource && !boardTrip.support) {
    const held = contacts.last?.agents.get(boardTrip.worker)?.carried.produce;
    if (held) {
      boardTrip.carriedTicks++;
      if (values.job === "board" && !boardTrip.cook) {
        const carrier = packet.robots.find(r => r.id === boardTrip.worker);
        assert.equal(carrier?.payload?.mass_kg, boardTrip.loadedKg, `Washed tray load changed at tick ${packet.tick}`);
      }
      const pads = contacts.grasp.pinchWitnesses(boardTrip.worker, "produce", cadFleet, GRASP_SURFACE_TOLERANCE_M);
      if (pads) {
        boardTrip.opposedTicks++;
        boardTrip.peakPadCompressionM = Math.max(boardTrip.peakPadCompressionM, -pads.index.gap_m, -pads.thumb.gap_m);
      }
      const [x, y, z] = held.p;
      boardTrip.travelM = Math.max(boardTrip.travelM, sinkSource.distanceTo(trayPosition.set(x, z, -y)));
      for (const [id, key] of [["prep-knife", "minKnifeGapM"], ["prep-knife-rest", "minKnifeStandGapM"]] as const) {
        for (const contact of contacts.world.gapsBetween({agent: "produce"}, {agent: id}, .4))
          boardTrip[key] = Math.min(boardTrip[key], contact.gap_m);
      }
    } else if (batch.completed.has("board") && batch.lots.produce.at === "board" && !batch.lots.produce.holder) {
      const support = contacts.world.restingSupport("produce", null, "fx_" + stations.board.fixture.replaceAll("-", "_"), .002, .88);
      if (support) boardTrip.support = support;
    }
  }
  if (boardTrip.support && !boardTrip.departureGapM) {
    const id = boardTrip.worker, release = cell.snapshot()?.releases.find(r => r.id === id && r.object === "produce");
    if (release?.exit) {
      if (cadFleet.visuals.has(id)) {
        assert(cadFleet.readToolFrame(id, wristPosition, wristRotation) && cadFleet.workContactReached(id, wristPosition, .055));
      }
      const gaps = contacts.world.gapsBetween({agent: id}, {agent: "produce"}, .4);
      boardTrip.departureGapM = Math.min(...gaps.map(c => c.gap_m));
      assert(Number.isFinite(boardTrip.departureGapM) && boardTrip.departureGapM >= .055 / 2,
        "Every part of the carrier must clear the seated tray before leaving the board");
    }
  }
  if (checkDressing && !batch.completed.has("lemon-dressing")) {
    const id = "side-dressing", holder = batch.lots[id].holder;
    const carried = holder && contacts.last?.agents.get(holder)?.carried[id];
    if (holder && carried) {
      const [x, y, z] = carried.p;
      sinkPickup ??= [...carried.p];
      caddyTrip.carrier = holder;
      caddyTrip.heldTicks++;
      caddyTrip.travelM = Math.max(caddyTrip.travelM, Math.hypot(x - sinkPickup[0], y - sinkPickup[1], z - sinkPickup[2]));
    }
  }
  if (checkDressing && caddyTrip.heldTicks && !caddyTrip.ovenSupport && !batch.lots["side-dressing"].holder &&
      batch.lots["side-dressing"].at === "combi") {
    const oven = "fx_" + stations.combi.fixture.replaceAll("-", "_");
    caddyTrip.ovenSupport = contacts.world.restingSupport("side-dressing", null, oven, .002, .88);
  }
  if (checkSteamPan && frozen.holder) {
    const carried = contacts.last?.agents.get(frozen.holder)?.carried["broccoli-stock"];
    if (carried) {
      if (!panTrip.heldTicks) {
        const [x, y, z] = contacts.cargoMotion("broccoli-stock")!.from.p;
        panTrip.pickupGapM = panOrigin.distanceTo(panPosition.set(x, z, -y));
      }
      const [x, y, z] = carried.p;
      panTrip.heldTicks++;
      panTrip.travelM = Math.max(panTrip.travelM, panOrigin.distanceTo(panPosition.set(x, z, -y)));
      const dog = packet.robots.find(r => r.id === frozen.holder && r.archetype_id === "quad-arm")?.pose_blender_m;
      const [cx, cy] = stations.combi.approach;
      panTrip.broadsideAtOven ||= Boolean(dog && Math.hypot(dog.x - cx, dog.y - cy) < .16 &&
        Math.abs(Math.cos(dog.yaw - stations.combi.yaw)) < .08);
    }
  }
  for (const trip of stockTrips) {
    if (trip.support) continue;
    for (const actor of contacts.last?.agents.values() ?? []) {
      const tray = actor.carried[trip.prop];
      if (!tray) continue;
      trip.worker = actor.id;
      if (trip.heldTicks === 0) {
        const from = contacts.cargoMotion(trip.prop)!.from.p;
        trip.pickupGapM = trip.start.distanceTo(carriedPosition.set(from[0], from[2], -from[1]));
      }
      const [x,y,z] = tray.p;
      const distance = trip.start.distanceTo(carriedPosition.set(x,z,-y));
      trip.heldTicks++;
      const carrier = cadFleet.visuals.get(actor.id);
      if ((!carrier && (trip.prop === "beans" || trip.prop === "produce")) ||
          ((carrier?.archetypeId === "quad-arm" || carrier?.archetypeId === "optimus") && trip.prop === "dry-pasta")) {
        trip.opposedTicks = (trip.opposedTicks ?? 0) + Number(contacts.grasp.opposedPinch(actor.id, trip.prop, cadFleet));
      }
      if (trip.job === "dry" && !stockRobots) {
        // With no surface in the 10 mm query radius, 10 mm is a conservative lower bound.
        trip.cabinetClearanceM ??= .01;
        for (const contact of contacts.world.gapsBetween({agent: trip.prop}, {fixture: "fx_holding_cab_1"}, .01)) {
          trip.cabinetClearanceM = Math.min(trip.cabinetClearanceM, contact.gap_m);
        }
      }
      trip.travelM = Math.max(trip.travelM, distance);
      trip.neighborContacts += actor.contacts.filter(c =>
        c.a.agent === trip.prop && c.b.fixture === "vessel:pasta-pan").length;
    }
    const lot = batch.lots[trip.prop];
    if (trip.heldTicks && !lot.holder && lot.at === trip.station) {
      const range = "fx_" + stations[trip.station].fixture.replaceAll("-", "_");
      const rest = contacts.world.restingSupport(trip.prop, null, range, .002, .88);
      if (rest) trip.support = {node: rest.b.node, normalZ: rest.normal[2], gapM: rest.gap_m};
    }
  }
  if (values.job === "soup-pass" && batch.completed.has("pasta-pass") && (parkedPasta || batch.lots["soup-pan"].holder)) {
    const pose = contacts.world.committedPose("pasta-pan")?.root;
    assert(pose, "The parked pasta pan must remain in the contact world");
    parkedPasta ??= pose;
    assert.deepEqual(pose, parkedPasta, `The parked pasta pan moved at tick ${packet.tick}`);
  }
  for (const trip of trips) {
    if (trip.support) continue;
    for (const actor of contacts.last?.agents.values() ?? []) {
      const pose = actor.carried[trip.pan];
      if (!pose) continue;
      const [x, y, z] = pose.p;
      if (trip.food === "soup") {
        const error = cell.soupCarryGripErrorM(actor.id);
        assert(error !== undefined, "Both staff hands must support the soup pan throughout the transfer");
        maxSoupGripErrorM = Math.max(maxSoupGripErrorM, error);
        const [qx, qy, qz, qw] = pose.q;
        const remaining = soupCapacity.retainedAt(soupAttitude.set(qx, qz, -qy, qw)) - batch.lots["soup-pan"].kg;
        minSoupFreeboardKg = Math.min(minSoupFreeboardKg ?? remaining, remaining);
      }
      carriedPosition.set(x, y, z);
      trip.first ??= carriedPosition.clone();
      if (Math.hypot(x - trip.first.x, y - trip.first.y) < 0.09) {
        trip.riseAtRangeM = Math.max(trip.riseAtRangeM, z - trip.first.z);
      }
      trip.carrier = actor.id;
      trip.heldTicks++;
      trip.travelM = Math.max(trip.travelM, trip.first.distanceTo(carriedPosition));
      const vertical = 1 - 2 * (pose.q[0] ** 2 + pose.q[1] ** 2);
      trip.maxTiltRad = Math.max(trip.maxTiltRad, Math.acos(Math.min(1, Math.max(-1, vertical))));
      const robot = trip.pan === "pasta-pan" ? packet.robots.find(r => r.id === actor.id) : undefined;
      if (robot?.archetype_id === "optimus") {
        if (trip.heldTicks === 1) trip.opposedAtPickup = contacts.grasp.opposedPinch(actor.id, trip.pan, cadFleet);
        const chassis = robot.pose_blender_m;
        trip.pickupChassis ??= new Vector3(chassis.x, chassis.y, 0);
        const range = trip.range!;
        if (!range.cleared || range.firstStepGapM === undefined) {
          const footTravel = Math.hypot(chassis.x - trip.pickupChassis.x, chassis.y - trip.pickupChassis.y);
          const panTravel = Math.hypot(x - trip.first.x, y - trip.first.y);
          panBounds.setFromObject(props.cargo.get(trip.pan)!, true);
          const {min_m: lo, max_m: hi} = pastaRange;
          const overlaps = panBounds.max.x >= lo[0] && panBounds.min.x <= hi[0] &&
            -panBounds.min.z >= lo[1] && -panBounds.max.z <= hi[1];
          const firstStep = range.firstStepGapM === undefined && footTravel >= .015;
          if (overlaps || firstStep) {
            // No pair within the query radius gives a conservative lower bound on clearance.
            const pairs = contacts.world.gapsBetween({agent: trip.pan}, {fixture: pastaRangeId}, rangeSearchM);
            const gap = pairs.reduce((nearest, p) => Math.min(nearest, p.gap_m), rangeSearchM);
            if (firstStep) range.firstStepGapM = gap;
            if (overlaps) {
              range.overlapFrames++;
              if (pairs.some(p => p.normal[2] > .88)) range.steelFrames++;
              range.minGapM = Math.min(range.minGapM, gap);
              if (Math.max(footTravel, panTravel) >= .015) {
                range.movingFrames++;
                range.minMovingGapM = Math.min(range.minMovingGapM, gap);
              }
            }
          }
          if (!overlaps && range.overlapFrames) range.cleared = true;
        }
        assert(cadFleet.readToolFrame(actor.id, wristPosition, wristRotation));
        const [qx, qy, qz, qw] = pose.q;
        gripToPan.set(qx, qz, -qy, qw).premultiply(wristRotation.invert());
        trip.gripToPan ??= gripToPan.clone();
        trip.maxGripFrameErrorRad = Math.max(trip.maxGripFrameErrorRad, trip.gripToPan.angleTo(gripToPan));
      }
    }
  }
  if (checkProduce && !produceTrip.sinkSupport && (produceTrip.carrier || contacts.cargoMotion("produce"))) {
    // A stance correction can move the wrist even after a rejected arm
    // command. Check the committed tray through withdrawal. The faucet
    // and its moving paddle are separate solids from the drainboard.
    for (const c of contacts.world.gapsBetween({agent: "produce"}, {fixture: sinkFixture}, .02)) {
      produceTrip.minSinkGapM = Math.min(produceTrip.minSinkGapM, c.gap_m);
      assert(c.gap_m >= -GRASP_SURFACE_TOLERANCE_M,
        `Loaded tray entered sink steel at tick ${packet.tick}, gap ${c.gap_m} m, shapes ${c.a.shape}/${c.b.shape}`);
    }
    for (const agent of ["rinse-supply", "rinse-sprayer"]) {
      assert(contacts.world.hasAgent(agent), `Missing sink solid ${agent}`);
      for (const c of contacts.world.gapsBetween({agent: "produce"}, {agent}, .002)) {
        assert(c.gap_m >= -GRASP_SURFACE_TOLERANCE_M,
          `Tray entered ${agent} at tick ${packet.tick}, gap ${c.gap_m} m, shapes ${c.a.shape}/${c.b.shape}`);
      }
    }
  }
  if (checkProduce && !witness.completed.includes("produce") && contacts.cargoMotion("produce")) {
    const holder = packet.robots.find(r => r.archetype_id === "optimus" && contacts.last?.agents.get(r.id)?.carried.produce);
    if (holder) {
      produceTrip.carrier = holder.id;
      const opposed = contacts.grasp.opposedPinch(holder.id, "produce", cadFleet);
      if (!produceTrip.heldTicks) produceTrip.opposedAtPickup = opposed;
      if (opposed) produceTrip.opposedTicks++;
      produceTrip.heldTicks++;
      const load = props.loadFor(batch, holder.id);
      assert(load && load.kg > 0, "The held tray must contribute its weight to the carrier");
      const grip = cell.trayGripFor(holder.id);
      assert(grip && grip.indexGapM !== null && grip.thumbGapM !== null &&
        grip.gravityMomentNm !== null && grip.twistNm !== null, "Each loaded step must have two measured steel contacts");
      assert.equal(grip.massKg, load.kg, "The grip display must include the same food and tray mass as the carrier");
      assert(Math.abs(grip.weightN - load.kg * 9.80665) < 1e-9, "The displayed force must equal the carried weight");
      assert(Number.isFinite(grip.twistNm) && grip.twistNm >= 0 && grip.twistNm <= grip.gravityMomentNm + 1e-9,
        "The twist required about the two witnesses must be a component of the gravity moment");
      produceTrip.maxIndexGapM = Math.max(produceTrip.maxIndexGapM, grip.indexGapM);
      produceTrip.maxThumbGapM = Math.max(produceTrip.maxThumbGapM, grip.thumbGapM);
      produceTrip.peakContactMomentNm = Math.max(produceTrip.peakContactMomentNm, grip.gravityMomentNm);
      produceTrip.peakPinchTwistNm = Math.max(produceTrip.peakPinchTwistNm, grip.twistNm);
      const bar = produce.getObjectByName("meal_grip")!.getWorldPosition(trayPosition);
      const horizontalLeverM = Math.hypot(load.centre.x - bar.x, load.centre.z - bar.z);
      produceTrip.loadedKg = load.kg;
      produceTrip.peakGravityMomentNm = Math.max(produceTrip.peakGravityMomentNm, load.kg * 9.80665 * horizontalLeverM);
      produce.getWorldQuaternion(trayRotation);
      const up = Math.max(-1, Math.min(1, 1 - 2 * (trayRotation.x ** 2 + trayRotation.z ** 2)));
      produceTrip.maxTiltRad = Math.max(produceTrip.maxTiltRad, Math.acos(up));
      produceTrip.travelM = Math.max(produceTrip.travelM, produceOrigin.distanceTo(produce.getWorldPosition(trayPosition)));
    }
  }
  if (checkProduce && !produceSetdown && produceTrip.carrier && batch.completed.has("produce") &&
      !batch.lots.produce.holder && batch.lots.produce.at === "sink") {
    const chassis = packet.robots.find(r => r.id === produceTrip.carrier)!.pose_blender_m;
    produceSetdown = {x: chassis.x, y: chassis.y};
  }
  if (produceSetdown && !produceTrip.departureGapM) {
    const id = produceTrip.carrier, release = cell.snapshot()!.releases.find(r => r.id === id && r.object === "produce");
    if (release?.target && cadFleet.readToolFrame(id, wristPosition, wristRotation) && cadFleet.workContactReached(id, wristPosition, .055)) {
      const nearby = contacts.world.gapsBetween({agent: id}, {agent: "produce"}, release.exit ? .25 : .025);
      if (release.exit) {
        const gap = Math.min(...nearby.map(c => c.gap_m));
        assert(Number.isFinite(gap) && gap >= .055 / 2, "The opened hand must clear the tray before the chassis backs away");
        produceTrip.departureGapM = gap;
      } else if (nearby.length) produceTrip.waitedBesideTray = true;
    }
  }
  if (produceTrip.departureGapM && !produceTrip.sinkSupport) {
    // The wrist can roll back into the seated load several steps after
    // clearing it. Follow every accepted step until the robot has left.
    const hand = {agent: produceTrip.carrier};
    for (const c of contacts.world.gapsBetween(hand, {agent: "produce"}, .25)) {
      produceTrip.minRetreatGapM = Math.min(produceTrip.minRetreatGapM, c.gap_m);
      assert(c.gap_m >= -GRASP_SURFACE_TOLERANCE_M,
        `Retreat crossed tray at tick ${packet.tick}, ${c.a.link}, gap ${c.gap_m} m`);
    }
    for (const solid of [{fixture: sinkFixture}, {agent: "rinse-supply"}, {agent: "rinse-sprayer"}]) {
      for (const c of contacts.world.gapsBetween(hand, solid, 0)) {
        assert(c.gap_m >= -GRASP_SURFACE_TOLERANCE_M,
          `Retreat crossed sink at tick ${packet.tick}, ${c.a.link} with ${c.b.fixture ?? c.b.agent}, gap ${c.gap_m} m`);
      }
    }
  }
  if ((tick + startOffset) % Math.round(1 / dt) === 0) {
    const heatedS = cell.advanceCooking();
    witness = cell.snapshot()!;
    if (recording) {
      const key = progressKey(batch.history.length, batch.assignments.values(), witness.portions, witness.soupTransfer);
      if (key !== progressSeen || heatedS > 0) {
        progressSeen = key;
        progressAt = batch.elapsedS;
      } else if (!witness.finished && batch.elapsedS - progressAt >= stallS) {
        const fallen = recorder?.fallen ?? [];
        stall = { tick, t: batch.elapsedS, sinceS: progressAt, fallen,
          assignments: [...batch.assignments].map(([worker, a]) =>
            ({ worker, job: a.id, phase: a.phase, progress: a.progress, fallen: fallen.includes(worker) })) };
      }
    }
    if (hasPrepHandoff(values.mode)) {
      const paid: boolean = values.opening === "storage" && !witness.prepClockOut;
      assert.equal(witness.people.some(p => p.id === "chef-prep"), paid);
      assert.equal(contacts.world.hasAgent("chef-prep"), paid);
      assert(contacts.world.hasAgent("chef-line"));
      if (!paid) {
        assert(!batch.assignments.has("chef-prep"));
        assert(!witness.traffic?.agents.some(agent => agent.id === "chef-prep"));
      }
      const prepSeconds: number = witness.prepClockOut?.atS ?? (paid ? batch.elapsedS : 0);
      assert(Math.abs(batch.humanOnShiftS - batch.elapsedS - prepSeconds) < 1e-5);
    }
    if (checkRinse && !washed.returned && washed.wetTicks && witness.completed.includes("wash") &&
      props.rinse.angle<1e-9 && !batch.rinseValveOpen && !props.rinse.spray.visible &&
      !witness.releases.some(r=>r.object==="rinse-sprayer")) {
      washed.returned=["rinse-sprayer","rinse-supply"].every(prop=>
        contacts.world.gapsBetween({agent:washed.worker},{agent:prop},.01).length===0);
    }
    if (produceSetdown && !produceTrip.sinkSupport && !witness.lots.produce.holder && witness.lots.produce.at === "sink" &&
        !witness.releases.some(r => r.id === produceTrip.carrier && r.object === "produce")) {
      const worker = packet.robots.find(r => r.id === produceTrip.carrier)!;
      const retreat = Math.hypot(worker.pose_blender_m.x - produceSetdown.x, worker.pose_blender_m.y - produceSetdown.y);
      const support = contacts.world.restingSupport("produce", null, sinkFixture, 0.002, 0.88);
      if (retreat > 0.20 && support && !contacts.world.gapsBetween({agent: worker.id}, {agent: "produce"}, 0.012).length) {
        produceTrip.clearRetreatM = retreat;
        produceTrip.sinkSupport = {node: support.b.node, normalZ: support.normal[2], gapM: support.gap_m};
      }
    }
    for (const c of controls) {
      if (c.released || !c.worker || !witness.completed.includes(c.job) || witness.releases.some(r => r.object === c.prop)) continue;
      c.released = contacts.world.gapsBetween({agent:c.worker}, {agent:c.prop}, .01).length === 0;
    }
    for (const trip of stockTrips) {
      const checkRelease = !cadFleet.visuals.has(trip.worker) ||
        (cadFleet.visuals.get(trip.worker)?.archetypeId === "optimus" && trip.prop === "dry-pasta");
      if (!trip.handClear && trip.support && checkRelease &&
          !witness.releases.some(r => r.id === trip.worker && r.object === trip.prop)) {
        trip.handClear = contacts.world.gapsBetween({agent: trip.worker}, {agent: trip.prop}, .012).length === 0;
      }
    }
    for (const trip of trips) {
      if (!trip.heldTicks || trip.support) continue;
      const lot = witness.lots[trip.pan];
      if (lot.holder === trip.carrier) trip.loadedKg = Math.max(trip.loadedKg, lot.kg);
      if (lot.holder || lot.at !== "pass") continue;
      const support = contacts.world.restingSupport(trip.pan, null, deliveredAt, 0.002, 0.88);
      if (support) trip.support = { node: support.b.node, normalZ: support.normal[2], gapM: support.gap_m };
    }
    if (checkTrayRelease && trayReleaseM === undefined) {
      const cook = witness.history.find(job => job.id === "load-veg")?.worker;
      const root = witness.people.find(p => p.id === cook)?.root;
      if (root && witness.releases.some(r => r.id === cook && r.object === "produce")) {
        trayStance ??= { x: root.x, y: root.y };
      } else if (root && trayStance) {
        trayReleaseM = Math.hypot(root.x - trayStance.x, root.y - trayStance.y);
      }
    }
    if (checkSteamPan && !frozen.holder && witness.completed.includes("broccoli-stock") &&
        contacts.applianceHeat().steamOn && witness.side) {
      panTrip.sealedHeatJ = Math.max(panTrip.sealedHeatJ, witness.side.steamHeatJ);
    }
    if (witness.elapsedS >= reportAt || witness.history.length > reportedJobs || witness.finished) {
      await writeShiftLine(
        JSON.stringify({
          t: witness.elapsedS,
          jobs: witness.completed,
          newlyCompleted: witness.history.slice(reportedJobs),
          boardTrayClear: checkBoard ? witness.boardTrayClear : undefined,
          passPanClear: passFood ? witness.passPanClear[passFood] : undefined,
          pickupHandoffs: witness.pickupHandoffs,
          takeovers: witness.takeovers,
          portions: witness.portions,
          servingHotel: props.tools.pan ? {step: props.tools.pan.step, held: props.tools.pan.held,
            origin: props.tools.pan.source.getWorldPosition(carriedPosition).toArray()} : undefined,
          assign: witness.assignments,
          people: witness.people,
          robots: packet.robots.map((r) => [r.id, r.pose_blender_m]),
          drives: packet.robots.map((r) => ({
            id: r.id,
            subgoal: r.raw_subgoal_blender_m,
            desired: r.desired_pose_blender_m,
            held: controller.isTaskDocked(r.id),
            stanceCorrection: controller.robots.find(robot => robot.id === r.id)?.task?.retry?.stance,
            bumperN: r.mechanics.contact.bumper_force_n,
            clearance: r.wm_fusion.min_clearance_m,
            effort: r.mechanics.actuators,
          })),
          contacts: witness.contacts.slice(0, 3),
          carrotCuts: witness.carrotCuts.strokes,
          vegetableTransfer: witness.vegetableTransfer,
          pastaTransfer: witness.pastaTransfer,
          pastaDrain: witness.pastaDrain,
          soupTransfer: witness.soupTransfer,
          soupAdditions: witness.soupAdditions,
          broccoliFinish: witness.broccoliFinish,
          stoveTools: witness.stoveTools,
          temperaturesC: witness.temperaturesC,
          cabinets: witness.cabinets,
          side: witness.side,
          releases: witness.releases,
          traffic: witness.traffic?.agents.map(({ id, state, waitFor, reason }) => ({
            id,
            state,
            waitFor,
            reason,
          })),
          ms: witness.contactStats?.ms,
          // Keep the effective clock and delay even without sensors or factors. Only finished stances
          // are in this snapshot. Closing a live stance here would change the slip measurement.
          ...(worldFleet ? {
            worldReadback: { ticks: ticksRun, readDelayTicks: readDelay, ...scenario, torques, torqueModels, floor, ...driveRecord() },
          } : {}),
          ...(digest ? { digest: digest.hex(), falls: recorder?.falls.length, fallen: recorder?.fallen } : {}),
        }),
      );
      reportAt = witness.elapsedS + interval;
      reportedJobs = witness.history.length;
    }
    // The batch accepts the dose before the robot has left the valve.
    // Keep recording the withdrawal through the last step into the aisle.
    witnessed = Boolean(values.job && witness.completed.some((id) => id === values.job) && controls.every(c => c.released) &&
      (values.job !== "soup-water" || !g1Fill || !witness.releases.some(r =>
        r.id === "g1-01" && r.object === "soup-addition-water-valve")) &&
      (values.job !== "produce" || !checkProduce || produceTrip.sinkSupport) &&
      (values.job !== "wash" || !checkRinse || washed.returned) &&
      stockTrips.every(t => (cadFleet.visuals.has(t.worker) && !(cadFleet.visuals.get(t.worker)?.archetypeId === "optimus" && t.prop === "dry-pasta")) || t.handClear) &&
      (!checkBoard || boardTrip.support && !witness.releases.some(r => r.id === boardTrip.worker && r.object === "produce")) &&
      (values.job !== "load-veg" || trayReleaseM !== undefined) &&
      (values.job !== "return-veg-tray" || emptyReturn.handClear &&
        !witness.releases.some(r => r.id === emptyReturn.worker && r.object === "produce")) &&
      (values.job !== "lemon-dressing" || !checkDressing || caddyTrip.ovenSupport) &&
      (!passFood || witness.passPanClear[passFood]) &&
      (values.job !== "broccoli-stock" || !checkSteamPan || panTrip.sealedHeatJ > 0));
    if (stall || witnessed || witness.finished || witness.elapsedS >= limit || (values["stop-at-fall"] && recorder?.falls.length)) break;
  }
}
await duty?.finish();
const final = cell.snapshot()!;
if (values.complete && final.finished && hasPrepHandoff(values.mode) && values.opening === "storage") {
  const exit = controller.map.waypoints.find(w => w.node === "receiving_dock_entry")!;
  const out = final.prepClockOut, handoff = final.history.find(job => job.id === "return-veg-tray");
  assert(out && handoff && out.atS > handoff.atS && out.atS < final.elapsedS);
  assert(Math.hypot(out.position[0] - exit.pos_m[0], out.position[1] - exit.pos_m[1]) <= .05);
}
const g1ValveDrawS = g1Fill && Number.isFinite(g1Fill.lastWetS) ? g1Fill.lastWetS - g1Fill.firstWetS : undefined;
const g1ValveClear = g1Fill && values.job === "soup-water" ? witnessed &&
  !contacts.world.gapsBetween({agent: "g1-01"}, {fixture: "vessel:soup-addition-water-valve"}, .055).length : undefined;
const paddle = checkRinse ? final.graspContacts.find(p => p.worker === washed.worker && p.prop === "rinse-sprayer") : undefined;
const boardGrasp = checkBoard ? final.graspContacts.find(a => a.worker === boardTrip.worker && a.prop === "produce") : undefined;
await writeShiftLine(
  JSON.stringify({
    mode: final.mode,
    extraArmDog: extraArmDog && {
      id: extraArmDog,
      jobs: final.history.filter(job => job.worker === extraArmDog).map(job => job.id),
    },
    extraOptimus: extraOptimus && {
      id: extraOptimus,
      jobs: final.history.filter(job => job.worker === extraOptimus).map(job => job.id),
    },
    opening: final.startAt,
    menu: final.menu,
    witnessedJob: witnessed ? values.job : undefined,
    mechanicsStepS: dt,
    elapsed: final.elapsedS,
    prepClockOut: final.prepClockOut,
    heatOnly: final.heatOnlyS,
    steamPanTrip: checkSteamPan ? panTrip : undefined,
    dressingTrip: checkDressing ? caddyTrip : undefined,
    rinse: checkRinse ? { ...washed, grasp: paddle } : undefined,
    beanTrayTrip: stockTrips.find(trip => trip.job === "beans"),
    dryPastaTrayTrip: stockTrips.find(trip => trip.job === "dry"),
    humanProduceTrip: humanProduce,
    produceTrip: checkProduce ? { ...produceTrip, grasp: final.graspContacts.find(
      a => a.worker === produceTrip.carrier && a.prop === "produce") } : undefined,
    jobs: final.completed,
    boardTrayClear: checkBoard ? final.boardTrayClear : undefined,
    passPanClear: passFood ? final.passPanClear[passFood] : undefined,
    boardTrip: checkBoard ? { ...boardTrip, grasp: boardGrasp } : undefined,
    assignments: final.assignments,
    history: final.history,
    pickupHandoffs: final.pickupHandoffs,
    takeovers: final.takeovers,
    served: final.dishes,
    portions: final.portions,
    temperaturesC: final.temperaturesC,
    side: final.side,
    staffedHours: { cooks: final.humanOnShiftS / 3600, robots: final.robotOnShiftS / 3600 },
    workHours: { cooks: final.humanWorkS / 3600, robots: final.robotWorkS / 3600 },
    heatedShelfWh: final.passHeatJ / 3600,
    servingSoup: final.servingSoup,
    servingPasta: final.servingPasta,
    carrotCuts: final.carrotCuts,
    vegetableTransfer: final.vegetableTransfer,
    produceCarryWrench: final.produceCarryWrench,
    dicedTrip: checkTrayRelease ? dicedTrip : undefined,
    trayReleaseM,
    emptyTrayReturn: checkEmptyReturn ? emptyReturn : undefined,
    minSoupFreeboardKg,
    maxSoupGripErrorM,
    parkedPasta,
    hotPanTrips: trips.map(({ first: _first, gripToPan: _gripToPan, pickupChassis: _pickupChassis, ...trip }) => trip),
    fixedControls: controls.length ? controls : undefined,
    carriedSoupSpilledKg: final.carriedSoupSpilledKg,
    pastaTransfer: final.pastaTransfer,
    pastaFill: final.pastaFill,
    pastaDrain: final.pastaDrain,
    soupTransfer: final.soupTransfer,
    soupAdditions: final.soupAdditions,
    g1ValveDrawS,
    g1ValveInBandS: g1Fill?.meteringBandS,
    g1ValveClear,
    broccoliFinish: final.broccoliFinish,
    stoveTools: final.stoveTools,
    staffBalance: Object.fromEntries(staffBalance),
    ...(armDogBody !== "authored" ? { armDogBody } : {}),
    ...(runFactors ? { factors: runFactors } : {}),
    ...(digest ? shiftRecord() : {}),
  }),
);
shiftReported = true;
if (recording) console.error(JSON.stringify({ wallS: (performance.now() - shiftStart) / 1000, ticks: ticksRun }));
assert.equal(packet.engine_backend, "rust-wasm-delassus-frob-lie");
assert(final.contactStats && final.contactStats.staticSolids > 1000);
if (values["check-torso-clearance"]) {
  let heldTicks = 0;
  for (const [cook, balance] of staffBalance) {
    for (const [id, prop] of Object.entries(balance.heldProps)) {
      heldTicks += prop.heldTicks;
      assert(prop.closest, `No measured torso clearance for ${cook} carrying ${id}`);
      assert.equal(prop.overlappingTicks, 0, `${cook} carrying ${id} crossed the torso in ${prop.overlappingTicks}/${prop.heldTicks} ticks; closest ${JSON.stringify(prop.closest)}`);
    }
  }
  assert(heldTicks > 0, "The replay did not exercise a cook carrying a prop");
}
if (values.job) assert(witnessed, "No witnessed completion of " + values.job);
if (recorder && (values.job === "board" || values.job === "soup-pass" || values.job === "soup-water")) {
  const world = recorder.report();
  assert.equal(world.falls.length, 0, "A robot fell during " + values.job);
  assert.equal(world.qpFailures.total, 0, "Controller failed during " + values.job);
  assert.equal(world.narrowphaseErrors.total, 0, "Contact solver failed during " + values.job);
  assert(!final.pickupHandoffs.some(h => h.job === values.job), "The assigned carrier must finish " + values.job);
}
if (checkBoard) {
  assert(boardTrip.opposedAtSink && boardTrip.carriedTicks > 30 && boardTrip.travelM > 2 &&
    boardTrip.support && boardTrip.departureGapM > 0,
    `Washed tray did not reach the board with verified grip and support (opposed at sink ${boardTrip.opposedAtSink}, ` +
    `${boardTrip.carriedTicks} carried ticks, ${boardTrip.travelM} m, supported ${!!boardTrip.support}, departure gap ${boardTrip.departureGapM} m)`);
  assert.equal(boardTrip.opposedTicks, boardTrip.carriedTicks, "Both pads must oppose the same original bar throughout the carry");
  assert(boardTrip.peakPadCompressionM <= PAD_GIVE_M + GRASP_SURFACE_TOLERANCE_M);
  if (boardTrip.cook) {
    assert.equal(boardTrip.cook.torsoTicks, boardTrip.carriedTicks, "Measure torso clearance throughout the washed tray carry");
    assert(boardTrip.cook.minTorsoGapM > 0, "The washed tray must clear the cook's torso");
  }
  for (const gap of [boardTrip.minKnifeGapM, boardTrip.minKnifeStandGapM])
    assert(Number.isFinite(gap) && gap > .0015, "The loaded tray must clear the knife and its steel stand at the board");
  assert(boardGrasp?.enforced && boardGrasp.overlapTicks.forbidden === 0 && boardGrasp.overlapTicks["past-give"] === 0);
}
if (checkRinse) {
  assert(paddle?.enforced && paddle.overlapTicks["pad-on-handle"] > 0, "Missing compliant rinse paddle contact");
  assert.equal(paddle.overlapTicks.forbidden, 0, "Rigid hand or off-handle contact at the rinse paddle");
  assert.equal(paddle.overlapTicks["past-give"], 0, "Rinse paddle compressed the lining beyond its travel");
  assert(washed.returned && washed.supported && washed.idleTicks>0 && washed.wetTicks>0);
  assert(washed.foodRays>0 && washed.foodRays+washed.boardRays===7);
  assert(Math.abs(washed.exposureS-washS)<1e-7 && washed.peakAngleRad>0 && washed.peakAngleRad<=.15);
}
for (const c of controls) {
  const audit = final.graspContacts.find(a => a.worker === c.worker && a.prop === c.prop);
  assert(audit?.enforced && !audit.overlapTicks.forbidden && !audit.overlapTicks["past-give"]);
  assert(c.released && c.workTicks > 30 && c.clearTicks > 0 && c.workS > 0);
  if (c.job === "wash") {
    assert(Math.abs(c.workS - washS) < 1e-6 && !batch.rinseValveOpen && props.rinse.trigger.rotation.z === 0,
      "The raw produce must receive its full rinse and the paddle must return after release");
  }
  if (c.job === "water") {
    assert(Math.abs(c.waterKg - minestroneIngredients.pastaWaterKg) < 1e-6);
    const jet = final.pastaFill;
    assert(Math.abs(jet.drawnKg - jet.receivedKg) < 1e-8 && jet.spilledKg === 0 && jet.airborneKg === 0);
    assert(jet.peakValveTravelM > 0 && jet.peakFlowKgS > 0 && jet.valveTravelM === 0 && jet.flowKgS === 0);
  }
}
for (const trip of trips) {
  assert(final.history.some(job => job.id === trip.food + "-pass" && job.worker === trip.carrier));
  assert(trip.heldTicks > 30 && trip.travelM > 8, trip.pan + " must cross the room in its carrier's grip");
  const carrier = packet.robots.find(r => r.id === trip.carrier);
  if (mixed && values.job === "pasta-pass") {
    if (!stockRobots || (isSupplyCrew(values.mode) && values.mode !== "one-cook-supply-g1")) assert.equal(trip.carrier, hasPrepHandoff(values.mode) ? "chef-line" : "chef-prep");
    else assert.equal(carrier?.archetype_id, "optimus");
  }
  if (trip.food === "pasta" && carrier?.archetype_id === "optimus") {
    const audit = final.graspContacts.find(a => a.worker === trip.carrier && a.prop === trip.pan);
    assert(trip.opposedAtPickup && audit?.enforced && !audit.overlapTicks.forbidden && !audit.overlapTicks["past-give"],
      "The pasta carrier must oppose both pads on the same bar and keep every rigid knuckle clear");
    assert(trip.riseAtRangeM > 0.04, "The robot must lift the pasta above the range before drawing it into the aisle");
    const range = trip.range!;
    assert(range.cleared && range.steelFrames > 0 && range.minGapM >= -1e-7,
      "The occupied pan must leave the surveyed range without intersecting its steel");
    assert(range.movingFrames > 0 && range.minMovingGapM > .04 && range.firstStepGapM !== undefined && range.firstStepGapM > .04,
      "The pan must clear the grate by 40 mm before the first step and during lateral withdrawal over the range");
    assert(trip.gripToPan && trip.maxGripFrameErrorRad < 0.035, "The full pan orientation must follow the accepted wrist");
  }
  assert(trip.loadedKg > 0 && trip.maxTiltRad < 8 * Math.PI / 180, trip.pan + " must travel loaded and upright");
  if (trip.food === "soup") {
    if (parkedPasta) {
      assert(contacts.world.restingSupport("pasta-pan", null, deliveredAt, .002, .88),
        "The pasta pan must still rest on the pass after the soup hand clears");
    }
    assert(maxSoupGripErrorM <= 0.015, "An accepted hand left its physical flange before the pan was seated");
    assert(minSoupFreeboardKg !== undefined && minSoupFreeboardKg >= 0, "Stock overtopped the flanges during the hot carry");
    if (!carrier) {
      const carried = staffBalance.get(trip.carrier)?.heldProps[trip.pan];
      assert(carried?.closest && carried.heldTicks > 30, "Measure the loaded soup pan against the cook throughout its carry");
      assert.equal(carried.overlappingTicks, 0, "The loaded soup pan must clear the cook's torso");
    }
    assert.equal(final.carriedSoupSpilledKg, 0, "Hot soup spilled on the route to service");
  }
  assert(!final.releases.some(release => release.object === trip.pan), trip.pan + " must be clear of the carrier on the serving shelf");
  assert(trip.support && trip.support.normalZ > 0.88 && Math.abs(trip.support.gapM) <= 0.002,
    trip.pan + " must be released onto the assigned steel worktop");
}
if (checkProduce) {
  assert(produceTrip.armFrames >= produceTrip.heldTicks && produceTrip.armFrames > 30 &&
    Number.isFinite(produceTrip.minArmChestGapM), "Reach, loaded carry and release must pass the rendered arm clearance check");
  const audit = final.graspContacts.find(a => a.worker === produceTrip.carrier && a.prop === "produce");
  assert(audit?.enforced && !audit.overlapTicks.forbidden && !audit.overlapTicks["past-give"], "The produce carrier crossed a rigid finger or exceeded pad give");
  assert(produceTrip.opposedAtPickup && produceTrip.heldTicks > 30 && produceTrip.travelM > 10, "Both pads must engage the bar before the tray crosses the kitchen");
  assert.equal(produceTrip.opposedTicks, produceTrip.heldTicks, "The index and thumb must oppose the same handle on every loaded step");
  assert(produceTrip.maxIndexGapM <= GRASP_SURFACE_TOLERANCE_M && produceTrip.maxThumbGapM <= GRASP_SURFACE_TOLERANCE_M,
    "A finger suspended inside the navigation margin cannot support the tray");
  assert(produceTrip.maxTiltRad < Math.PI / 36, "Raw vegetables must travel within five degrees of level");
  assert(produceTrip.minSinkGapM <= .002, "The held tray must reach the sink before its release");
  assert(produceTrip.clearRetreatM > 0.20 && produceTrip.sinkSupport,
    "The opened hand and chassis must clear the tray while the actual sink steel supports it");
  assert(produceTrip.waitedBesideTray && produceTrip.departureGapM > 0,
    "The robot must open beside the seated tray and wait until the finger pads clear it");
  assert(final.history.some(h => h.id === "produce" && h.worker === produceTrip.carrier), "The grasping robot must deliver the tray");
}
for (const trip of stockTrips) {
  const {min_m: lo, max_m: hi} = controller.map.static_aabbs.find(b => b.id === stations[trip.station].fixture)!;
  const toRange = Math.hypot(Math.max(lo[0] - trip.start.x, 0, trip.start.x - hi[0]),
    Math.max(lo[1] + trip.start.z, 0, -trip.start.z - hi[1]));
  assert(trip.pickupGapM < .001 && trip.heldTicks > 30 && trip.travelM >= toRange,
    trip.prop + " must travel from its original storage shelf in the carrier's accepted grasp");
  assert(final.history.some(h => h.id === trip.job && h.worker === trip.worker));
  assert.equal(trip.neighborContacts, 0, "Lowering the tray must clear the neighboring pasta hotel's rolled rim");
  if (trip.prop === "produce") assert(trip.coolerOpenAtPickup, "The cook must take the original bin through the open cooler door");
  if (trip.job === "dry" && !stockRobots) {
    assert(trip.cabinetClearanceM !== undefined && trip.cabinetClearanceM >= -1e-7, "The dry tray must clear the holding cabinet");
  }
  if (trip.prop === "dry-pasta" && !cadFleet.visuals.has(trip.worker)) {
    const carried = staffBalance.get(trip.worker)?.heldProps[trip.prop];
    assert(carried?.closest && carried.heldTicks > 30, "Measure the cook and loaded dry tray throughout the carry");
    assert.equal(carried.heldTicks, trip.heldTicks, "Check torso clearance on every accepted dry-tray frame");
    assert.equal(carried.overlappingTicks, 0, "The loaded dry tray must clear the cook's torso");
    assert(trip.handClear, "The cook must withdraw the hand from the supported macaroni carrier");
  }
  if (trip.prop === "dry-pasta" && (cadFleet.visuals.get(trip.worker)?.archetypeId === "quad-arm" ||
      cadFleet.visuals.get(trip.worker)?.archetypeId === "optimus")) {
    assert.equal(trip.opposedTicks, trip.heldTicks, "Both jaw/finger pads must retain the same dry-pasta handle throughout the loaded carry");
    if (cadFleet.visuals.get(trip.worker)?.archetypeId === "optimus") {
      assert(trip.handClear, "Optimus must open and withdraw clear of the supported dry-pasta tray");
      const grasp = final.graspContacts.find(pair => pair.worker === trip.worker && pair.prop === trip.prop);
      assert(grasp?.enforced && grasp.overlapTicks["pad-on-handle"] > 0, "Optimus must hold dry-pasta through enforced pad-on-handle contact");
      assert.equal(grasp.overlapTicks["past-give"], 0, "Optimus dry-pasta pinch must stay within pad give");
      assert.equal(grasp.overlapTicks.forbidden, 0, "Optimus dry-pasta transfer must have zero forbidden overlaps");
    }
  }
  if ((trip.prop === "beans" || trip.prop === "produce") && !cadFleet.visuals.has(trip.worker)) {
    assert(trip.handClear, "The empty hand must clear the supported " + trip.prop + " tray");
    const grasp = final.graspContacts.find(pair => pair.worker === trip.worker && pair.prop === trip.prop);
    assert(grasp?.enforced, "The cook's hand and the " + trip.prop + " carrier must both use fitted contact geometry");
    assert.equal(trip.opposedTicks, trip.heldTicks, "The cook must retain the loaded " + trip.prop + " handle on both pads");
    assert.equal(grasp.overlapTicks.forbidden, 0, "Every rigid " + trip.prop + " fitting must clear every cook link");
    assert.equal(grasp.overlapTicks["past-give"], 0, "The " + trip.prop + " handle must stay within the glove's measured give");
  }
  assert(trip.support && trip.support.normalZ > .88 && Math.abs(trip.support.gapM) <= .002,
    trip.prop + " must rest on its assigned " + trip.station + " fixture");
}
if (checkDressing) {
  assert(caddyTrip.heldTicks > 30 && caddyTrip.travelM > 10, "The dressing caddy must travel from sink to combi in the accepted grasp");
  assert(caddyTrip.ovenSupport, "The original caddy must reach a bearing surface in the combi");
  assert(!batch.lots["side-dressing"].holder && final.history.some(h => h.id === "lemon-dressing" && h.worker === caddyTrip.carrier),
    "The carrier must set the caddy down at the oven");
  const balance = staffBalance.get(caddyTrip.carrier);
  if (balance) {
    const load = balance.heldProps["side-dressing"];
    assert(load?.closest && load.heldTicks >= caddyTrip.heldTicks && load.overlappingTicks === 0,
      "The cook must keep the caddy outside both torso hulls throughout the carry");
  }
}
if (checkSteamPan) {
  assert(panTrip.collectedFromOpenFreezer && panTrip.heldTicks > 30 && panTrip.pickupGapM !== undefined &&
    panTrip.pickupGapM <= .002 && panTrip.travelM > 8.5,
    "The original frozen pan must travel from the open freezer in its carrier's accepted grip");
  assert(final.history.some(h => h.id === "broccoli-stock" && h.worker === panTrip.carrier), "The carrying worker must place the pan");
  assert(panTrip.sealedHeatJ > 0, "The released broccoli must receive heat behind the sealed combi door");
  if (values.mode === "one-cook-g1" || values.mode === "one-cook-mobile" || isSupplyCrew(values.mode)) {
    if (hasPrepHandoff(values.mode)) assert(["chef-line", "chef-prep"].includes(panTrip.carrier));
    else assert.equal(panTrip.carrier, "chef-prep");
  }
  else if (mixed) assert(panTrip.broadsideAtOven, "The arm-dog must fit the loaded pan beside the oven and holding bank");
}
if (values.job === "knife" || values.complete && values.opening === "storage") {
  assert(final.carrotCuts.strokes > 0 && final.carrotCuts.fractureWorkJ > 0, "No measured carrot cuts");
}
if (values.job === "load-veg" || values.complete && values.opening === "storage") {
  const poured = final.vegetableTransfer;
  assert(trayReleaseM !== undefined && trayReleaseM > 0.20, "The tipping cook must clear the supported tray under contact");
  assert(
    poured?.complete && poured.receivedKg > 0 && poured.remainingKg < 1e-9 &&
      poured.spilledTotalKg < 1e-9,
    "The accepted carrier did not empty into the soup pot and return to its rest",
  );
  const loadedCarry = final.produceCarryWrench?.loaded;
  if (loadedCarry && loadedCarry.evaluatedSteps > 0) {
    assert(
      loadedCarry.feasible && loadedCarry.refusedSteps === 0 &&
        loadedCarry.opposedRightSteps === loadedCarry.evaluatedSteps &&
        loadedCarry.opposedLeftSteps === loadedCarry.evaluatedSteps &&
        loadedCarry.peakForceResidualN < 1e-9 && loadedCarry.peakMomentResidualNm < 1e-9 &&
        loadedCarry.capacity.calibration === "modeled",
      `Unconstrained bilateral loaded produce carry failed audit: ${JSON.stringify(loadedCarry)}`,
    );
  }
}
if (checkEmptyReturn) {
  assert(emptyReturn.rack && emptyReturn.drainboard && emptyReturn.handClear &&
    emptyReturn.heldTicks > 30 && emptyReturn.travelM > 10 && emptyReturn.kg > 0,
    "The original empty GN must cross the kitchen in the cook's grip and rest on the soiled-dish table");
  assert(final.history.some(h => h.id === "return-veg-tray" && h.worker === emptyReturn.worker));
  assert(!final.releases.some(r => r.id === emptyReturn.worker && r.object === "produce"),
    "The cook must back away from the supported dirty tray without striking the dish table");
  const emptyCarry = final.produceCarryWrench?.empty;
  if (emptyCarry && emptyCarry.evaluatedSteps > 0) {
    assert(
      emptyCarry.feasible && emptyCarry.refusedSteps === 0 &&
        emptyCarry.opposedRightSteps === emptyCarry.evaluatedSteps &&
        emptyCarry.opposedLeftSteps === emptyCarry.evaluatedSteps &&
        emptyCarry.peakForceResidualN < 1e-9 && emptyCarry.peakMomentResidualNm < 1e-9 &&
        emptyCarry.capacity.calibration === "modeled",
      `Unconstrained bilateral empty produce return failed audit: ${JSON.stringify(emptyCarry)}`,
    );
  }
}
if (checkValve || values.complete && values.opening === "storage") {
  const water = final.soupAdditions.firstWater;
  assert(
    water.complete && Math.abs(water.received.waterKg - minestroneIngredients.firstWaterKg) < 1e-8 &&
      Object.values(water.spilled).every((kg) => kg === 0),
    "Half a cup must reach the kettle before the vegetables",
  );
  if (g1Fill) {
    if (values.job === "soup-water") {
      assert(g1ValveClear && water.valveTravelM === 0 && water.flowKgS === 0 && water.airborne.waterKg === 0,
        "G1 must withdraw from the closed soup valve with no water still in flight");
    }
    const meteredKgS = 2.2 * 3.785411784 / 60 * (0.0015 / 0.015);
    assert(water.peakValveTravelM >= 0.0015 && water.peakValveTravelM < 0.003,
      "The palm must reach the 1.5 mm metering stroke without doubling it");
    assert(g1ValveDrawS && g1ValveDrawS > 0 && g1ValveDrawS < 1.25 * minestroneIngredients.firstWaterKg / meteredKgS,
      "The accepted palm must sustain the metering stroke while the half cup is drawn");
    assert(g1Fill.meteringBandS >= 0.85 * g1ValveDrawS,
      "At least 85% of the draw must occur within 0.2 mm of the 1.5 mm metering setpoint");
  }
}
if (values.job === "pasta-in" || values.complete && values.opening === "storage") {
  const macaroni = final.pastaTransfer;
  assert(
    macaroni.complete && macaroni.receivedKg > 0 && macaroni.spilledTotalKg < 1e-9 &&
      macaroni.onCartonKg < 1e-9 && macaroni.airborneKg < 1e-9,
    "The fed macaroni carton must finish on its rest",
  );
}
if (values.job === "drain" || values.complete && values.opening === "storage") {
  const d = final.pastaDrain;
  assert(
    d.complete && d.runoffKg > 0 && d.drainedWaterKg >= d.runoffKg && d.pastaInPanKg > 0 &&
      d.oilInPanKg > 0 && d.spilledKg === 0 && d.basketFoodKg < 1e-8,
    "Cooked pasta and oil must reach the hotel pan",
  );
}
if (values.job === "probe" || values.complete && values.opening === "storage") {
  const soup = final.soupTransfer;
  assert(
    soup.complete && soup.probeC !== null && soup.probeC >= (165 - 32) * 5 / 9 &&
      soup.depositedKg > 0 && soup.spilledKg === 0 && soup.carriedKg + soup.airborneKg < 1e-8,
    "The hot soup must cross into its service pan and the ladle must return",
  );
}
for (
  const [job, receipt] of [["broth", final.soupAdditions.broth], [
    "beans-in",
    final.soupAdditions.beans,
  ]] as const
) {
  if (values.job !== job && !(values.complete && values.opening === "storage")) continue;
  assert(
    receipt.complete && Object.values(receipt.spilled).every((kg) => kg === 0),
    "Food spilled during " + job,
  );
  const r = receipt.received;
  assert(job === "broth" ? r.waterKg > 0 && r.pasteKg > 0 && r.seasoningKg > 0 : r.beansKg > 0, job);
}
if (values.job === "broccoli-finish" || values.complete && values.opening === "storage" && final.side) {
  const d = final.broccoliFinish;
  assert(
    d.complete && d.drainedKg > 0 && d.juiceIntoPanKg > 0 && d.margarineIntoPanKg > 0 &&
      d.juiceAirborneKg + d.margarineAirborneKg + d.juiceSpilledKg + d.margarineSpilledKg < 1e-8 &&
      d.rocks > 0,
    "The steamed broccoli must drain and receive its dressing in the supported pan",
  );
}
if (values.complete) {
  assert(final.finished, "The accepted physical service did not finish before the time limit");
  if (extraArmDog || extraOptimus) {
    assert(Math.abs(final.robotOnShiftS - 4 * final.elapsedS) < 1e-4, "Expected four robots on shift");
  }
  if (values.mode === "one-cook-mobile" && values.opening === "storage" && values.menu === "minestrone") {
    const mobile = final.history.filter(job => job.worker === "mobile-manip-01");
    assert.deepEqual(mobile.map(job => job.id), ["water"]);
    assert(final.history.every(job => job.worker === "chef-prep" || job.worker === "mobile-manip-01"));
    assert(Math.abs(final.robotOnShiftS - final.elapsedS) < 1e-5 && Math.abs(final.humanOnShiftS - final.elapsedS) < 1e-5);
  }
  if (values.mode === "one-cook-supply-g1" && values.opening === "storage" && values.menu === "minestrone") {
    const jobsFor = (worker: string) => final.history.filter(entry => entry.worker === worker).map(entry => entry.id);
    const valves = jobsFor("g1-01");
    assert.deepEqual(valves.toSorted(), ["soup-water", "water"]);
    assert(jobsFor("quad-arm-01").includes("base") && jobsFor("optimus-01").includes("produce"));
    assert(jobsFor("optimus-01").includes("pasta-pass"));
    for (const job of ["soup-pass", "serve"] as const) assert(jobsFor("chef-prep").includes(job));
    assert(Math.abs(final.robotOnShiftS - 3 * final.elapsedS) < 1e-4 && Math.abs(final.humanOnShiftS - final.elapsedS) < 1e-5);
  }
  assert.equal(final.dishes.length, 5);
  assert.deepEqual(final.portions, { soup: 25, pasta: 25, broccoli: values.menu === "minestrone" ? 0 : 25 });
  assert(final.dishes.every((dish) => dish.soupKg > 0 && dish.pastaKg > 0));
  if (final.side) {
    assert(final.side.served.length === 5 && final.side.served.every((dish) => dish.portions === 5));
  }
}
