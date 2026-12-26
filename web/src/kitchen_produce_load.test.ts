import {expect, test} from "bun:test";
import {Box3, CylinderGeometry, Group, InstancedMesh, Matrix4, Mesh, Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {produceMassProperties} from "./kitchen/produce_load";
import {ProduceBilateralCarry} from "./kitchen/produce_carry";
import {rotateInertiaWorld,solveGraspWrench} from "./kitchen/pour_wrench";
import {MealProps} from "./kitchen/meal_props";
import {KitchenMealService, mealStations, minestroneIngredients} from "./kitchen/meal_service";
import {measureKitchenLab} from "./kitchen/meal_thermal";
import {KitchenStaffCrew, parseStaffManifest} from "./kitchen/kitchen_staff";
import {handModel, handPoses} from "./kitchen/staff_hand_contacts";
import {visibleSolids} from "./kitchen/meal_contacts";
import {GraspContacts} from "./kitchen/meal_grasp_contacts";
import {composePose, interpolatePose, invertPose, meshSolids, planarPose, solidGap, SpatialContactWorld, transformPoint, vesselAgentDef, type LinkMotion, type RigidPose, type SolidShape} from "./kitchen/spatial_contacts";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url);
const bytes = (file:string) => Bun.file(new URL(file, dir)).arrayBuffer();
const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json",dir)).json();
thermal.initSync({module:await bytes("thermal/fs_kitchen_engine_bg.wasm")});
const stations = mealStations(manifest.fixtures), loader = new GLTFLoader();
const lab = measureKitchenLab(thermal);
const ready = () => MealProps.load(stations, async id => (await loader.parseAsync(await bytes("meal/"+id+".glb"),"")).scene);

test("all three cooks can close thumb and index on the board pan without contacting its welded stem", async () => {
  const tray = (await ready()).cargo.get("produce")!;
  const button = tray.getObjectByName("cook bail") as Mesh;
  const tubes = tray.children.filter((n): n is Mesh => n instanceof Mesh && n.name === "welded bail support");
  expect(tubes).toHaveLength(2);
  tray.updateWorldMatrix(true, true);
  const panInverse = tray.matrixWorld.clone().invert();
  const inPan = (mesh: Mesh) => meshSolids(mesh, new Matrix4().multiplyMatrices(panInverse, mesh.matrixWorld));
  const stems = tubes.flatMap(inPan);
  expect(stems).toHaveLength(2);

  // Stationary pan and cook at 571.1 s in the storage-start Chrome shift. The
  // pan has a small measured roll and pitch where it settled on the board.
  const pan: RigidPose = {p: [1.754319286, 13.951546419, .933177971],
    q: [-.000259867, .000559791, .706935363, .707277889]};
  const root = {x: 1.945667895, y: 13.401460715, yaw: Math.PI / 2};
  const goal = transformPoint(pan, [button.position.x, -button.position.z, button.position.y]);
  const manifest = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", dir)).json());
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], visibleSolids(tray)));
  world.detachVessel("produce", pan);
  const grasp = new GraspContacts(world);
  grasp.measure("produce", tray);
  for (const preset of ["p95", "p50", "p05"] as const) {
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch({staff_id: "cook", preset, seq: 1, activity: "prep", at: root, goal: root, gesture: "touch",
      work_point: {x: goal[0], y: goal[1], z: goal[2]}});
    let frame = crew.frames()[0]!;
    for (let tick = 0; tick < 80; tick++) frame = crew.step(1 / 30)[0]!;
    const hand = handPoses(preset, frame.bones, frame.hand_sockets, frame.gesture, {...frame.digit_angles}, 0);
    const fingers = handModel(preset).bones.filter(b => b.name.endsWith("_R"));
    world.registerAgent({id: preset, kind: "human", links: fingers.map(b => ({id: b.name, shapes: [{kind: "hull", points: b.vertices}]}))});
    world.setAgentPose(preset, planarPose(root.x, root.y, root.yaw), hand);
    for (const bone of fingers) {
      const shape: SolidShape = {kind: "hull", points: bone.vertices};
      for (const stem of stems) expect(solidGap(shape, hand[bone.name]!, stem, pan).gap, preset + " " + bone.name).toBeGreaterThan(.0015);
    }
    const pinch = grasp.pinchWitnesses(preset, "produce", {visuals: new Map(), saveWorkGrip: () => undefined}, 0);
    expect(pinch, preset).not.toBeNull();
  }

  // Replay the rejected taller thumb motion through the same continuous
  // collision solver as the live cook. Both rigid tubes participate.
  const thumb = handModel("p95").bones.find(b => b.name === "thumb_03_R")!;
  const inv = invertPose(pan);
  const move: LinkMotion = {
    from: composePose(inv, {p: [1.963292144, 13.977688424, 1.112098779], q: [-.068206820, -.493148678, .802676693, -.328424020]}),
    to: composePose(inv, {p: [1.956778630, 13.978834053, 1.110159366], q: [-.058638662, -.506948409, .797289688, -.322325877]}),
  };
  const sweepWorld = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const glove: SolidShape = {kind: "hull", points: thumb.vertices};
  sweepWorld.addFixture("weld", stems.map(shape => ({shape})));
  sweepWorld.registerAgent({id: "cook", kind: "human", links: [{id: thumb.name, shapes: [glove]}]});
  const sweep = (motion: LinkMotion) => sweepWorld.resolve([{id: "cook", root: motion, links: {[thumb.name]: motion}}]).agents.get("cook")!;
  const clear = sweep(move);
  expect(clear.fraction).toBe(1);
  expect(clear.contacts).toHaveLength(0);
  const closest = stems.map(shape => ({shape, ...solidGap(glove, move.to, shape, null)})).sort((a, b) => a.gap - b.gap)[0]!;
  const strike = {q: move.to.q, p: new Vector3(...move.to.p).addScaledVector(new Vector3(...closest.n), -closest.gap - .003).toArray()};
  expect(solidGap(glove, strike, closest.shape, null).gap).toBeLessThan(0);
  const blocked = sweep({from: move.to, to: strike});
  expect(blocked.fraction).toBeLessThan(1);
  expect(blocked.contacts[0]?.b.fixture).toBe("weld");
});

test("the P50 thumb clears the formed stem while rotating the loaded bin on the kettle rest", async () => {
  // Both steel and glove move in this recorded 30 Hz kettle step. The cook's feet stay planted.
  const pan: LinkMotion = {
    from: {p: [14.389253491, 8.193026881, 1.293930498], q: [.000178750, .251100118, -.000046370, .967961103]},
    to: {p: [14.389771404, 8.193026881, 1.294615101], q: [.000178493, .256398684, -.000047348, .966571094]},
  };
  const root = planarPose(13.777740561, 8.144575955, .000259195);
  const fromQ: RigidPose["q"] = [-.801562992, -.240385494, .493725486, .236530607];
  const toQ: RigidPose["q"] = [-.804503319, -.242688887, .487288927, .237541607];
  const links: Record<string, LinkMotion> = {
    thumb_02_R: {
      from: {p: [14.447700769, 7.985832801, 1.410570488], q: fromQ},
      to: {p: [14.449616650, 7.985931300, 1.409636009], q: toQ},
    },
    thumb_03_R: {
      from: {p: [14.472638807, 7.997728233, 1.425166048], q: fromQ},
      to: {p: [14.474370931, 7.997700031, 1.424641340], q: toQ},
    },
  };
  const thumb = handModel("p50").bones.filter(b => b.name in links).map(b => ({
    id: b.name, shapes: [{kind: "hull" as const, points: b.vertices}],
  }));
  expect(thumb).toHaveLength(2);
  const sweep = (steel: SolidShape[]) => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent({id: "cook", kind: "human", links: thumb});
    world.registerAgent(vesselAgentDef("produce", [0, 0, 0], steel));
    world.sweepCarried("cook");
    return world.resolve([{id: "cook", root: {from: root, to: root}, links, carried: {produce: pan}}]).agents.get("cook")!;
  };

  // Rebuild the previous 3.8 mm radius upper tube, including its weld 6 mm from the knob centre.
  const bend = new Vector3(.027, .139, .1585), knob = new Vector3(.027, .154, .2085);
  const axis = knob.clone().sub(bend);
  const length = axis.length() - .006;
  axis.normalize();
  const former = new Mesh(new CylinderGeometry(.0038, .0038, length, 16));
  former.position.copy(bend).addScaledVector(axis, length / 2);
  former.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), axis);
  former.updateMatrixWorld();
  const blocked = sweep(meshSolids(former));
  expect(blocked.fraction).toBeCloseTo(.2538, 3);
  expect(blocked.contacts[0]?.b.link).toBe("thumb_02_R");
  expect(blocked.contacts[0]?.gap_m).toBeCloseTo(.000298, 5);

  const tray = (await ready()).cargo.get("produce")!;
  tray.updateWorldMatrix(true, true);
  const inPan = tray.matrixWorld.clone().invert();
  const steel = tray.children.filter((m): m is Mesh => m instanceof Mesh && m.name === "welded bail support")
    .flatMap(m => meshSolids(m, new Matrix4().multiplyMatrices(inPan, m.matrixWorld)));
  expect(steel).toHaveLength(2);
  const free = sweep(steel);
  expect(free.fraction).toBe(1);
  expect(free.contacts).toHaveLength(0);
  for (let i = 0; i <= 64; i++) {
    const panPose = interpolatePose(pan, i / 64);
    for (const link of thumb) for (const tube of steel) {
      const thumbPose = interpolatePose(links[link.id]!, i / 64);
      expect(solidGap(link.shapes[0]!, thumbPose, tube, panPose).gap).toBeGreaterThan(.003);
    }
  }
});

test("the twelve raw ingredients lie on the actual insert, clear of each other and both welded handles", async () => {
  const tray = (await ready()).cargo.get("produce")!;
  tray.position.set(0, 0, 0);
  tray.quaternion.identity();
  tray.updateWorldMatrix(true, true);
  const insert = tray.getObjectByName("prep-board-insert")!;
  const deck = new Box3().setFromObject(insert, true);
  const raw = insert.parent!;
  const food = raw.children.filter((item): item is Mesh => item instanceof Mesh &&
    Boolean(item.name) && item !== insert && item.name !== "produce pan bottom");
  const steel = [...raw.children, ...tray.children].filter((item): item is Mesh =>
    item instanceof Mesh && item !== insert && !food.includes(item));
  expect(food).toHaveLength(12);
  expect(steel.some(item => item === tray.getObjectByName("cook bail"))).toBe(true);
  expect(steel.filter(item => item.name === "welded robot yoke")).toHaveLength(4);
  for (const [i, ingredient] of food.entries()) {
    const bounds = new Box3().setFromObject(ingredient, true);
    expect(bounds.min.y).toBeCloseTo(deck.max.y, 8);
    expect(bounds.min.x).toBeGreaterThan(deck.min.x);
    expect(bounds.max.x).toBeLessThan(deck.max.x);
    expect(bounds.min.z).toBeGreaterThan(deck.min.z);
    expect(bounds.max.z).toBeLessThan(deck.max.z);
    for (const other of [...food.slice(i + 1), ...steel]) {
      for (const a of meshSolids(ingredient)) for (const b of meshSolids(other)) {
        expect(solidGap(a, null, b, null).gap).toBeGreaterThan(0);
      }
    }
  }
  const diced = tray.getObjectByName("diced vegetable pour chute")!.parent!;
  let pieces = 0;
  for (const group of diced.children) if (group instanceof InstancedMesh) {
    const transform = new Matrix4(), pos = group.geometry.getAttribute("position");
    for (let i = 0; i < group.count; i++) {
      group.getMatrixAt(i, transform);
      const bounds = new Box3();
      for (let j = 0; j < pos.count; j++)
        bounds.expandByPoint(new Vector3().fromBufferAttribute(pos, j).applyMatrix4(transform));
      expect(bounds.min.x).toBeGreaterThan(deck.min.x);
      expect(bounds.max.x).toBeLessThan(deck.max.x);
      expect(bounds.min.z).toBeGreaterThan(deck.min.z);
      expect(bounds.max.z).toBeLessThan(deck.max.z);
      pieces++;
    }
  }
  expect(pieces).toBe(96);
});

test("weigh the six chilled lots, steel, board and both welded bails in the live load frame", async () => {
  const props = await ready(), batch = new KitchenMealService(stations,lab,"hybrid","minestrone","storage");
  const tray = props.cargo.get("produce")!, groups = tray.children.filter(n => n instanceof Group);
  const raw = groups.find(n => n.getObjectByName("carrot-on-board"))!;
  const cut = groups.find(n => n.getObjectByName("diced vegetable pour chute"))!;
  const observed = produceMassProperties(tray,raw,cut), foodKg = batch.lots.produce.kg;
  // Independently swept triangle first moments, measured on the cold shelf.
  expect(observed.rawCentre.x).toBeCloseTo(.002180,5);
  expect(observed.rawCentre.y).toBeCloseTo(.047465,5);
  expect(observed.rawCentre.z).toBeCloseTo(.013496,5);
  // The removable board alone accounts for 15 mm of PE across the 159 × 307 mm insert.
  expect(observed.tare.kg).toBeGreaterThan(.159*.307*.015*950 + .30);
  batch.lots.produce.holder = "carrier";
  const witness = props.loadFor(batch,"carrier")!;
  const local = tray.worldToLocal(witness.centre.clone());
  expect(witness.kg).toBeCloseTo(observed.tare.kg+foodKg,9);
  expect(props.loadFor(batch,"other")).toBeNull();
  tray.position.set(1.3,.25,-4.6);
  tray.rotation.set(.4,-1.1,.8);
  const posed = props.loadFor(batch,"carrier")!;
  expect(posed.centre.distanceTo(tray.localToWorld(local.clone()))).toBeLessThan(1e-9);
  expect(posed.kg).toBe(witness.kg);
  // Moving one actual ingredient changes precisely its own first moment, also in a rotated world.
  const onion = raw.getObjectByName("onion")!;
  onion.position.x+=.032;
  const shifted = produceMassProperties(tray,raw,cut);
  expect(shifted.rawCentre.clone().sub(observed.rawCentre).distanceTo(
    new Vector3(.032*minestroneIngredients.onionKg/foodKg,0,0))).toBeLessThan(1e-9);
  const stalk=raw.getObjectByName("celery")!;
  raw.remove(stalk);
  expect(()=>produceMassProperties(tray,raw,cut)).toThrow("Missing solid for recipe ingredient: celery");
});

test("only diced vegetables still in the mounted tray contribute to the carrier load", async () => {
  const props=await ready(), batch=new KitchenMealService(stations,lab,"hybrid","minestrone","storage");
  const tray=props.cargo.get("produce")!, weight=minestroneIngredients;
  const trayKg=batch.lots.produce.kg, owner="carrier";
  batch.completed.add("knife");
  batch.lots.produce.holder=owner;
  props.update(batch);
  const full=props.loadFor(batch,owner)!;
  const fullMoment=tray.worldToLocal(full.centre.clone()).multiplyScalar(full.kg);
  const diced=tray.getObjectByName("diced vegetable pour chute")!.parent!;
  const groups=diced.children.filter(n=>n instanceof InstancedMesh);
  expect(groups.map(g=>g.count)).toEqual([24,24,24,24]);
  const groupKg=[weight.carrotKg,weight.zucchiniKg+weight.spinachKg,weight.celeryKg,weight.onionKg+weight.cabbageKg];
  const moment=new Vector3(), transform=new Matrix4();
  for(const [j,node] of groups.entries())for(let i=0;i<node.count;i++){
    node.getMatrixAt(i,transform);
    const point=tray.worldToLocal(node.localToWorld(new Vector3().setFromMatrixPosition(transform)));
    moment.addScaledVector(point,groupKg[j]!/node.count);
  }
  props.vegetablePour.stockEmpty();
  const empty=props.loadFor(batch,owner)!;
  expect(full.kg-empty.kg).toBeCloseTo(trayKg,9);
  const emptyMoment=tray.worldToLocal(empty.centre.clone()).multiplyScalar(empty.kg);
  expect(fullMoment.sub(emptyMoment).distanceTo(moment)).toBeLessThan(1e-8);
});

test("the mirrored upper-left carry knob and its welded support tubes are weighed into tare mass/inertia and clear food (frob-3kmgq)", async () => {
  const props = await ready(), batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  const tray = props.cargo.get("produce")!, groups = tray.children.filter(n => n instanceof Group);
  const raw = groups.find(n => n.getObjectByName("carrot-on-board"))!;
  const cut = groups.find(n => n.getObjectByName("diced vegetable pour chute"))!;
  const carryKnob = tray.getObjectByName("carry cook grip left") as Mesh;
  const carryTubes = tray.children.filter((n): n is Mesh => n instanceof Mesh && n.name === "carry cook grip support");
  const carryAnchor = tray.getObjectByName("meal_grip_cook_carry_left");
  expect(carryKnob).toBeDefined();
  expect(carryAnchor).toBeDefined();
  expect(carryTubes).toHaveLength(2);
  expect(carryAnchor!.position.distanceTo(carryKnob.position)).toBeLessThan(1e-9);
  const fullTare = produceMassProperties(tray, raw, cut);
  tray.remove(carryKnob);
  const withoutKnob = produceMassProperties(tray, raw, cut);
  // 17.5 mm faceted 304 stainless sphere weighs 21.70575 g.
  expect(fullTare.tare.kg - withoutKnob.tare.kg).toBeCloseTo(0.02170575, 6);
  const expectedDMoment = carryKnob.position.clone().multiplyScalar(fullTare.tare.kg - withoutKnob.tare.kg);
  expect(fullTare.tare.moment.clone().sub(withoutKnob.tare.moment).distanceTo(expectedDMoment)).toBeLessThan(1e-6);
  // Removing the two 7.6 mm OD / 1 mm wall tubes drops tare by their exact hollow-cylinder stainless mass.
  for (const tube of carryTubes) tray.remove(tube);
  const withoutCarryHandle = produceMassProperties(tray, raw, cut);
  const carryTubeLenM = (0.154 + 0.0047 - 0.037) + Math.hypot(0.022, 0.0047, 0.0465) - 0.006;
  const expectedTubeKg = carryTubeLenM * Math.PI * (0.0038 ** 2 - 0.0028 ** 2) * 7900;
  expect(withoutKnob.tare.kg - withoutCarryHandle.tare.kg).toBeCloseTo(expectedTubeKg, 5);
  expect(fullTare.tare.inertiaOrigin[0]).toBeGreaterThan(withoutCarryHandle.tare.inertiaOrigin[0]);
  expect(fullTare.tare.inertiaOrigin[2]).toBeGreaterThan(withoutCarryHandle.tare.inertiaOrigin[2]);
});

test("all three cooks close simultaneous opposed R+L board pinches clear of all welded stems with feasible free-carry equilibrium at mu=0.6 and mu=0.3 (frob-3kmgq)", async () => {
  const props = await ready(), batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  batch.completed.add("knife");
  props.update(batch);
  const tray = props.cargo.get("produce")!;
  const rightKnob = tray.getObjectByName("cook bail") as Mesh;
  const leftKnob = tray.getObjectByName("carry cook grip left") as Mesh;
  const stems = tray.children
    .filter((n): n is Mesh => n instanceof Mesh && (n.name === "welded bail support" || n.name === "carry cook grip support"))
    .flatMap(m => {
      tray.updateWorldMatrix(true, true);
      const inv = tray.matrixWorld.clone().invert();
      return meshSolids(m, new Matrix4().multiplyMatrices(inv, m.matrixWorld));
    });
  expect(stems).toHaveLength(4);

  const pan: RigidPose = {
    p: [1.754319286, 13.951546419, 0.933177971],
    q: [-0.000259867, 0.000559791, 0.706935363, 0.707277889],
  };
  const goalR = transformPoint(pan, [rightKnob.position.x, -rightKnob.position.z, rightKnob.position.y]);
  const goalL = transformPoint(pan, [leftKnob.position.x, -leftKnob.position.z, leftKnob.position.y]);
  const midX = 0.5 * (goalR[0] + goalL[0]), midY = 0.5 * (goalR[1] + goalL[1]);
  const root = { x: midX, y: midY - 0.59, yaw: Math.PI / 2 };
  const rigManifest = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", dir)).json());
  const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], visibleSolids(tray)));
  world.detachVessel("produce", pan);
  const grasp = new GraspContacts(world);
  grasp.measure("produce", tray);
  const dyn = props.produceDynamicsLocal(batch.lots.produce.kg, true);

  for (const preset of ["p95", "p50", "p05"] as const) {
    const crew = new KitchenStaffCrew(rigManifest);
    const wf = preset === "p95" ? 0.35 : 0;
    crew.dispatch({
      staff_id: "cook", preset, seq: 1, at: root, goal: root,
      activity: "prep", gesture: "touch", carry_hand: "both", left_pinch: true,
      work_point: { x: goalR[0], y: goalR[1], z: goalR[2] },
      left_work_point: { x: goalL[0], y: goalL[1], z: goalL[2] },
      grip_frame: wf !== 0 ? { L: { wrist_flex_rad: wf }, R: { wrist_flex_rad: wf } } : undefined,
    });
    let frame = crew.frames()[0]!;
    for (let tick = 0; tick < 80; tick++) frame = crew.step(1 / 30)[0]!;
    const hands = handPoses(preset, frame.bones, frame.hand_sockets, frame.gesture, { ...frame.digit_angles }, 0);
    const digits = handModel(preset).bones;
    world.registerAgent({ id: preset, kind: "human", links: digits.map(b => ({ id: b.name, shapes: [{ kind: "hull", points: b.vertices }] })) });
    world.setAgentPose(preset, planarPose(root.x, root.y, root.yaw), hands);
    for (const bone of digits) {
      const shape: SolidShape = { kind: "hull", points: bone.vertices };
      for (const stem of stems) {
        expect(solidGap(shape, hands[bone.name]!, stem, pan).gap, `${preset} ${bone.name}`).toBeGreaterThan(0.0004);
      }
    }
    const rPinch = grasp.pinchWitnesses(preset, "produce", { visuals: new Map(), saveWorkGrip: () => undefined }, 0);
    const lPinch = grasp.leftPinchWitnesses(preset, "produce", 0, "carry");
    expect(rPinch, `${preset} right pinch`).not.toBeNull();
    expect(lPinch, `${preset} left carry pinch`).not.toBeNull();
    const padContacts = grasp.staffPadContacts(preset, "produce", 0.004, "carry");
    for (const padMu of [0.6, 0.3]) {
      const res = solveGraspWrench({
        dynamics: {
          massKg: dyn.kg,
          comKitchen: transformPoint(pan, dyn.comLocalKitchen),
          inertiaWorld: rotateInertiaWorld(dyn.inertiaLocal, pan.q),
          linearAccelKitchen: [0, 0, 0],
          angularVelKitchen: [0, 0, 0],
          angularAccelKitchen: [0, 0, 0],
        },
        rollerSupports: [],
        padContacts,
        wrists: { R: frame.bones.hand_R?.head, L: frame.bones.hand_L?.head },
        freeCarry: true,
        capacity: { padMu },
      });
      expect(res.feasible, `${preset} mu=${padMu}`).toBe(true);
      expect(res.mode).toBe("two-hand");
      expect(res.forceResidualN).toBeLessThan(1e-9);
      expect(res.momentResidualNm).toBeLessThan(1e-9);
      expect(res.saturation.maxRatio).toBeLessThan(0.8);
    }
  }
});

test("ProduceBilateralCarry records refusal in leg audit even when held pose is statically feasible and guards NaN sockets", () => {
  const tray = new Group();
  const rGrip = new Group(); rGrip.name = "meal_grip_cook"; rGrip.position.set(0.15, 0, 0);
  const lGrip = new Group(); lGrip.name = "meal_grip_cook_carry_left"; lGrip.position.set(-0.15, 0, 0);
  tray.add(rGrip, lGrip);
  tray.position.set(0, 1.0, 0);
  tray.updateMatrixWorld(true);
  const carry = new ProduceBilateralCarry(tray);
  const from = planarPose(0, 0, 0, 1.0);
  const input = {
    leg: "loaded" as const,
    dynamics: {
      kg: 2.5,
      comLocalKitchen: [0, 0, 0] as [number, number, number],
      inertiaLocal: [0.02, 0.02, 0.02, 0, 0, 0] as [number, number, number, number, number, number],
    },
    padContacts: [
      { hand: "R" as const, link: "thumb_03_R", point: [0.15, 0, 1.01] as [number, number, number], normalIntoTray: [0, 0, -1] as [number, number, number], gapM: -0.0005 },
      { hand: "R" as const, link: "index_03_R", point: [0.15, 0, 0.99] as [number, number, number], normalIntoTray: [0, 0, 1] as [number, number, number], gapM: -0.0005 },
      { hand: "L" as const, link: "thumb_03_L", point: [-0.15, 0, 1.01] as [number, number, number], normalIntoTray: [0, 0, -1] as [number, number, number], gapM: -0.0005 },
      { hand: "L" as const, link: "index_03_L", point: [-0.15, 0, 0.99] as [number, number, number], normalIntoTray: [0, 0, 1] as [number, number, number], gapM: -0.0005 },
    ],
    wrists: { R: [0.15, -0.08, 1.0] as [number, number, number], L: [-0.15, -0.08, 1.0] as [number, number, number] },
    opposedRight: true,
    opposedLeft: true,
  };

  // Step 1: stationary hold is feasible.
  expect(carry.observeAccepted(from, 1 / 30, input, false).feasible).toBe(true);
  // Step 2: violent jump exceeds capacity so gateMotion refuses and holds stationary pose.
  const gated = carry.gateMotion({ from, to: planarPose(0, 0, 0, 2.0) }, 1 / 30, input);
  expect(gated.refused).toBe(true);
  expect(gated.feasibility.feasible).toBe(false);
  expect(gated.motion.to).toEqual(from);
  // Observing the held stationary pose with refused=true must NOT report feasible=true, reason="ok".
  carry.observeAccepted(gated.motion.to, 1 / 30, input, true);
  const audit = carry.snapshot().loaded;
  expect(audit.evaluatedSteps).toBe(2);
  expect(audit.feasibleSteps).toBe(1);
  expect(audit.refusedSteps).toBe(1);
  expect(audit.feasible).toBe(false);
  expect(audit.reason).toBe(gated.feasibility.reason);

  // NaN pinch sockets in motion() must fail closed to holding `from`.
  const validHands = { pinch_grip_R: [0.15, 0, 1.0] as [number, number, number], pinch_grip_L: [-0.15, 0, 1.0] as [number, number, number] };
  const nanHands = { pinch_grip_R: [Number.NaN, 0, 1.0] as [number, number, number], pinch_grip_L: [-0.15, 0, 1.0] as [number, number, number] };
  const heldFrom = carry.motion({ sockets_from: nanHands, sockets_to: validHands });
  expect(heldFrom.to).toBe(heldFrom.from);
  const heldTo = carry.motion({ sockets_from: validHands, sockets_to: nanHands });
  expect(heldTo.to).toBe(heldTo.from);
});
