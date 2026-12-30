import { expect, test } from "bun:test";
import { Box3, BoxGeometry, Group, Matrix4, Mesh, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { fittedStaffRetreatClear, type MovingFixtures, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealTraffic, staffTrafficAgent, trafficBlockers, trafficDispatch } from "./kitchen/meal_traffic";
import { MealProps } from "./kitchen/meal_props";
import { StockpotInlet } from "./kitchen/meal_pot_filler";
import { stockpotOpening } from "./kitchen/meal_pour";
import {
  KitchenMealService,
  mealStations,
  type FloorPoint,
  type MealWorker,
  minestroneIngredients as recipe,
} from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { meshSolids, planarPose, solidGap, type RigidPose } from "./kitchen/spatial_contacts";

const dir = new URL("../static/kitchen/", import.meta.url);
const file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader();
const model = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const manifest = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
const st = mealStations(manifest.fixtures);
const rig = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
const room = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  manifest,
);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(engine);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, m: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

test("dry valve alignment waits for 300 ms of uninterrupted contact at the accepted palm", async () => {
  const { soupAdditions: tap } = await MealProps.load(st, name => model("meal/" + name + ".glb"));
  const palm = new Vector3(), skin = .001;
  const ready = (at: Vector3 | undefined, dt: number) => tap["dryContactReady"](at, skin, dt);
  for (const hz of [30, 32]) {
    const n = Math.ceil(.30 * hz);
    for (let i = 1; i < n; i++) expect(ready(palm, 1 / hz)).toBe(false);
    expect(ready(palm, 1 / hz)).toBe(true);
    expect(ready(palm, 1 / hz)).toBe(false);
    expect(ready(undefined, 1 / hz)).toBe(false);
  }
  expect(ready(palm, .15)).toBe(false);
  expect(ready(palm, .15)).toBe(true);
  expect(ready(palm, .20)).toBe(false);
  expect(ready(undefined, .01)).toBe(false);
  expect(ready(palm, .20)).toBe(false);
  const moved = new Vector3(skin * 1.01, 0, 0);
  expect(ready(moved, .15)).toBe(false);
  expect(ready(moved, .15)).toBe(true);
});

test("a glancing G1 retreat centres the rubber from the dry contact, clear of the valve face", async () => {
  const { soupAdditions: tap } = await MealProps.load(st, name => model("meal/" + name + ".glb"));
  const button = tap["button"], axis = tap["forward"];
  // Measured 32 Hz rim contact, and neighbouring approaches from both sides.
  const normal = new Vector3(-.7447, .4613, .4823).normalize();
  const palm = button.clone().addScaledVector(axis, -.025);
  const node = new Group();
  const pad = { node, geometry: new BoxGeometry(.002, .002, .002), mounting: new Matrix4(),
    selector: { agent: "g1-01", link: "right.hand", shape: [0] } };
  for (const lateral of [-.019, .017, .019, .021]) {
    node.position.copy(button).addScaledVector(axis, .006);
    node.position.y += .024;
    node.position.z += lateral;
    expect(tap["padTravel"](pad)).toBe(0);
    tap["alignRubber"](pad, palm, normal);
    const { retreat, shift, correction } = tap["alignment"]!;
    expect(retreat.distanceTo(palm)).toBeCloseTo(.050, 10);
    expect(shift.clone().sub(palm).dot(axis)).toBeCloseTo(-.050, 10);
    expect(correction.length()).toBeLessThanOrEqual(.030 + 1e-12);
    const centre = node.position.clone().add(shift.clone().sub(palm));
    node.position.copy(centre);
    expect(tap["padTravel"](pad)).toBe(0);
    node.position.addScaledVector(axis, .050);
    expect(tap["padTravel"](pad)).toBeCloseTo(.007, 8);
  }
  expect(tap.snapshot().firstWater.remainingDose.waterKg).toBe(recipe.firstWaterKg);
});

test("the soiled table supports both totes and leaves room for the returning vegetable pan", async () => {
  const bounds = manifest.fixtures.find((f: { fixture_id: string }) => f.fixture_id === st["dish-return"].fixture).world_aabb_m;
  const room = manifest.room_shell;
  const equipment = addRichKitchenProps(new Scene(), room.width_m, room.depth_m, room.ceiling_height_m);
  const totes = ["soiled-tote-blue", "soiled-tote-steel"].map(id => equipment.getObjectByName(id) as Mesh);
  const props = await MealProps.load(st, id => model("meal/" + id + ".glb"));
  const batch = new KitchenMealService(st, lab, "human", "minestrone", "pass");
  props.update(batch);
  const bin = props.cargo.get("produce")!, solids = visibleSolids(bin);
  // First refused forward movement with the two totes at their old depth on this table.
  const handApproach: RigidPose = {
    p: [9.937801471885999, 18.828586762133263, 1.0772470956152989],
    q: [-.005657114777585155, .0058345152870154845, .7070827097528021, .7070841513231599],
  };
  for (const tote of totes) {
    expect(tote).toBeInstanceOf(Mesh);
    const box = new Box3().setFromObject(tote, true);
    expect(box.min.x).toBeGreaterThan(bounds.min_m[0]);
    expect(box.max.x).toBeLessThan(bounds.max_m[0]);
    expect(-box.min.z).toBeLessThan(bounds.max_m[1]);
    expect(-box.max.z - bounds.min_m[1]).toBeGreaterThan(.33);
    expect(box.min.y).toBeCloseTo(bounds.max_m[2], 6);
    const gaps = () => Math.min(...meshSolids(tote).flatMap(b => solids.map(a => solidGap(a, handApproach, b, null).gap)));
    expect(gaps()).toBeGreaterThan(.10);
    if (tote === totes[0]) {
      tote.position.z = -19.12;
      tote.updateWorldMatrix(true, false);
      expect(gaps()).toBeLessThan(-.001);
    }
  }
});

// The trained run caught the P95's swinging left glove on rack 7 while
// parking, then the route to the broth stayed pinned for 929.5 seconds.
// These two incoming legs reproduce that contact with the current gait.
// Preserve their precision. A shorter step catches the ring finger first.
function walkFromRack(
  hz: number, contacts: ServiceContacts, crew: KitchenStaffCrew, cad: KitchenCadFleet,
  fleet: CommissaryFleetController, props: MealProps, batch: KitchenMealService,
) {
  const id = "chef-line", rack = "fx_speedrack_7", dt = 1 / hz, packet = fleet.snapshot();
  const [x, y] = hz === 30 ? [10.64898998977027, 9.223413775649716] : [10.65108998977027, 9.222013775649716];
  const goal: FloorPoint = [13.375999999826275, 7.8030000002051025];
  const parking: FloorPoint = [x - 2.207662548710802, y - 3.468156912783597];
  const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m, {
    admitStaffRetreat: (cook, _fixture, to, yaw, arm) =>
      fittedStaffRetreatClear(contacts.world, crew, cook, to, yaw, dt, undefined, arm),
  });
  let seq = 0;
  crew.dispatch({ staff_id: id, seq: ++seq, preset: "p95", at: { x, y, yaw: -2.896365108481062 },
    goal: { x: x - 3.8803284294100915, y: y - .97110827404148 }, activity: "walk" });
  let elapsed = 0, revision = -1, stopped = 0, escaped = false;
  let committedGapM = Infinity;
  let atHit: FloorPoint | undefined;
  for (let tick = 0; tick < 18 * hz; tick++) {
    if (tick === (hz === 30 ? 13 : 14)) {
      crew.dispatch({ staff_id: id, seq: ++seq, goal: { x: parking[0], y: parking[1] }, activity: "walk" });
    }
    const motions = crew.propose(dt), current = traffic.current(id);
    if (current?.state === "yield" && current.braceArm) motions[0] = crew.steadyFreeArm(id, current.braceArm);
    const accepted = contacts.resolve(cad, packet, packet, motions, () => {}, props.physical(batch, motions), new Map(), dt, [], undefined,
      { pose: (actor, fraction) => crew.previewFraction(actor, fraction), physical: poses => props.physical(batch, poses) });
    const result = contacts.last!.agents.get(id)!;
    crew.commitFraction(id, accepted.get(id)!);
    const frame = crew.frames()[0]!, at: FloorPoint = [frame.root.x, frame.root.y];
    expect(frame.audit.stance_z_err_m).toBeLessThan(.001);
    if (!atHit) {
      const hit = result.contacts.find(c => c.a.link === "pinky_01_L" && c.b.fixture === rack && c.b.shape === 129);
      if (!hit || result.fraction >= .001) continue;
      const gaps = contacts.world.gapsBetween({ agent: id, link: "pinky_01_L" }, { fixture: rack, shape: 129 }, .001);
      committedGapM = Math.min(...gaps.map(g => g.gap_m));
      expect(committedGapM).toBeGreaterThan(0);
      expect(committedGapM).toBeLessThan(.001);
      expect(Math.hypot(at[0] - 10.18496149, at[1] - 8.65995285)).toBeLessThan(.007);
      expect(Math.abs(frame.root.yaw + 2.110966945)).toBeLessThan(.001);
      expect(Math.hypot(hit.point[0] - 10.49991, hit.point[1] - 8.56036, hit.point[2] - .786553)).toBeLessThan(.001);
      atHit = at;
      traffic.observe(0, [staffTrafficAgent(frame, "idle")]);
      revision = traffic.plan(id, at, parking).revision;
      traffic.dispatchedWalk(id, [parking]);
    }
    if (escaped && frame.phase === "standing" && Math.hypot(at[0] - goal[0], at[1] - goal[1]) < .05) {
      console.info(JSON.stringify({ rack, hz, atHit, committedGapM, stopped, apron: at }));
      return seq;
    }
    if (!current?.waitFor && !escaped && result.fraction < .02) stopped++;
    elapsed += dt;
    if (elapsed < .16 && current) continue;
    traffic.observe(elapsed, [staffTrafficAgent(frame, escaped ? "crossing" : "idle")], trafficBlockers(contacts.last, contacts.doorIds));
    elapsed = 0;
    if (traffic.revision(id) === revision) continue;
    // The broth assignment arrives during the step off the rack. It must
    // not cancel separation or leave the cook walking toward the old bay.
    const plan = traffic.plan(id, at, goal, 0);
    revision = plan.revision;
    const move = trafficDispatch(plan, at);
    if (plan.waitFor === rack) {
      expect(stopped).toBeGreaterThan(hz);
      expect(plan.braceArm).toBe("L");
      expect(move.facing).toBeCloseTo(frame.root.yaw, 8);
    } else if (current?.waitFor === rack && move.toGoal) {
      expect(Math.hypot(at[0] - atHit[0], at[1] - atHit[1])).toBeGreaterThan(.1);
      expect(contacts.world.gapsBetween({ agent: id }, { fixture: rack }, .01)).toHaveLength(0);
      escaped = true;
    }
    crew.dispatch({ staff_id: id, seq: ++seq, goal: { x: move.stand[0], y: move.stand[1], yaw: move.facing ?? move.yaw },
      via: move.via.map(([x, y]) => ({ x, y })), walk_facing_rad: move.facing, activity: "walk" });
  }
  throw Error(JSON.stringify({ hz, atHit, stopped, escaped, root: crew.frames()[0]?.root, plan: traffic.current(id),
    contact: contacts.last?.agents.get(id)?.contacts[0] }));
}

async function transfer(
  job: "soup-water" | "broth" | "beans-in",
  preset: "p05" | "p50" | "p95",
  fault?: "lid" | "parked-lid" | "no-rest" | "lost-rest" | "tray-on-rack",
  sameRoom?: { props?: MealProps; batch?: KitchenMealService },
  hz = 30,
  fromRack = false,
) {
  const covered = fault === "lid", first = job === "soup-water";
  const b = sameRoom?.batch ?? new KitchenMealService(st, lab, "human");
  const worker: MealWorker = {
    id: preset === "p95" ? "chef-line" : "chef-prep",
    role: "cook",
    position: [0, 0],
    atDock: () => true,
    handReady: (a) => a.id !== job,
  };
  for (let s = 0; s < 15000 && b.assignments.get(worker.id)?.id !== job; s++) b.advance(1, [worker]);
  const a = b.assignments.get(worker.id)!;
  expect(a.id).toBe(job);
  const props = sameRoom?.props ?? await MealProps.load(st, (id) => model("meal/" + id + ".glb")),
    adds = props.soupAdditions;
  if (sameRoom) {
    sameRoom.props = props;
    sameRoom.batch = b;
  }
  // The two cooks deposit these pantry carriers on the ranges during a cold start.
  if (!first) {
    props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
    props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
    props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
    props.vegetablePour.stockEmpty();
    if (fault === "tray-on-rack") {
      // Actual transform immediately after the P50 released the upright GN onto its bearings.
      b.lots.produce.at = "soup";
      props.accept("produce", {
        p: [14.374487011495024, 8.193030278772667, st.soup.work[2] + 0.3411524858122605],
        q: [0.00012544110403744924, 0.00812580954555345, -0.0000010194467238320779, 0.999966977196107],
      });
    } else {
      expect(b.lots.produce.at).toBe("dish-return");
    }
  }
  props.update(b);
  const removeSaddle = () => {
    const rest = adds.root.getObjectByName("stockpot can tipping rests")!;
    rest.position.x += 0.45;
    rest.updateWorldMatrix(true, true);
  };
  if (fault === "no-rest") removeSaddle();
  const kitchen = await model("assets/commissary_catering_3200.glb"), shell = manifest.room_shell;
  if (fromRack) {
    const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
    installEquipmentContacts(kitchen, manifest, await model("fixtures/equipment_contacts.glb"));
  }
  const contacts = new ServiceContacts(
    kitchen,
    createKitchenMovers(kitchen, manifest),
    addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m),
    manifest.fixtures,
  );
  adds.connectBearings(contacts.world);
  const cad = new KitchenCadFleet(),
    fleet = new CommissaryFleetController(room, "service"),
    crew = new KitchenStaffCrew(rig);
  fleet.startServiceShift("human");
  const packet = fleet.snapshot(), d = st.soup, dx = Math.cos(d.yaw), dy = Math.sin(d.yaw);
  const dt = 1 / hz, phases = new Set<string>();
  const activeKey = job === "beans-in" ? "beansKg" : "waterKg";
  const keyForJob = first ? "firstWater" : job === "broth" ? "broth" : "beans";
  const dose = adds.snapshot()[keyForJob].remainingDose;
  let approach = 0, seq = 0, last = "", stuck = 0, priorMass = 0, lifted = false, returned = false;
  if (fromRack) seq = walkFromRack(hz, contacts, crew, cad, fleet, props, b);
  let receipt = adds.snapshot()[keyForJob];
  let handAwayFrames = 0, remainingWithHandAway: number | null = null;
  let unsupportedFrames = 0;
  let blockedTrayFrames = 0;
  let retainedAtLoss: number | null = null;
  let airborneAtLoss = 0, receivedAtLoss = 0;
  let bearingTouches = 0, maximumWeightN = 0, minimumGapM = Infinity, minimumNormalZ = 1;
  let armLadleGapM = Infinity;
  const initialFood = b.soup.foodKg, initialWater = b.soup.waterKg + b.soup.evaporatedKg;
  for (let tick = 0; tick < 4500; tick++) {
    const plan = adds.plan(b, a, preset)!;
    let x = 0, y = 0;
    for (let reach = 0.36; reach < 1.05; reach += 0.025) {
      x = plan.stancePoint.x - reach * dx;
      y = -plan.stancePoint.z - reach * dy;
      if (walk.clear([x, y], [x, y])) break;
    }
    const withdraw = first && !covered && receipt.phase === "press" &&
      receipt.remainingDose.waterKg < dose.waterKg - 0.009 && handAwayFrames < 18;
    const goal = { x, y, yaw: d.yaw },
      aim = plan.target.clone(),
      key = plan.key + "/" + approach + (withdraw ? "/release-valve" : "");
    if (withdraw) aim.addScaledVector(new Vector3(dx, 0, -dy), -0.12);
    if (approach < 2) {
      aim.y += 0.14;
      if (!approach) {
        aim.x = x + 0.20 * dx;
        aim.z = -y - 0.20 * dy;
      }
    }
    if (key !== last) {
      crew.dispatch({
        staff_id: worker.id,
        preset,
        seq: ++seq,
        ...(seq === 1 ? { at: { x: x - 0.70 * dx, y: y - 0.70 * dy, yaw: d.yaw } } : {}),
        goal,
        walk_facing_rad: d.yaw,
        activity: "prep",
        carry_hand: plan.held ? "right" : "both",
        free_hand: "tuck",
        gesture: plan.gesture,
        torso_yaw_rad: plan.torsoYawRad,
        right_elbow_swivel_rad: plan.rightElbowSwivelRad,
        work_point: { x: aim.x, y: -aim.z, z: aim.y },
      });
      if (last.split("/").slice(0, 2).join("/") !== plan.key.split("/").slice(0, 2).join("/")) stuck = 0;
      last = key;
      phases.add(plan.key.split("/")[1]!);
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
    const r = contacts.last!.agents.get(worker.id)!;
    // A cut step can end in one that is refused for good: in three meals the cook held the empty tin over its tray to the end.
    if (receipt.phase === "park") expect(r.fraction).toBe(1);
    if (fault === "tray-on-rack" && r.fraction === 0 && r.contacts.some(c =>
      c.a.link === "ring_02_L" && c.b.fixture === "vessel:produce" && c.gap_m >= 0 && c.gap_m < .0015)) {
      expect(contacts.world.restingSupport("produce", null, "vessel:soup-tipping-rest", .002, .88)).not.toBeNull();
      if (++blockedTrayFrames === 24) break;
    }
    for (const c of r.touches) {
      if (c.a.agent === plan.toolId && c.b.fixture === "vessel:soup-addition-tipping-rest" && c.compliant) {
        expect(c.gap_m).toBeGreaterThanOrEqual(-0.000451);
        expect(c.penetrating).not.toBe(true);
        if (c.normal[2] > 0.90) {
          bearingTouches++;
          minimumGapM = Math.min(minimumGapM, c.gap_m);
          minimumNormalZ = Math.min(minimumNormalZ, c.normal[2]);
        }
      }
    }
    for (const [id, p] of Object.entries(r.carried)) if (p) props.accept(id, p);
    crew.commitFraction(worker.id, r.fraction);
    const f = crew.frames()[0]!,
      hand = f.sockets.pinch_grip_R,
      palm = new Vector3(hand[0], hand[2], -hand[1]);
    if (approach < 2 && aim.distanceTo(palm) < 0.065) approach++;
    if (covered || fault === "parked-lid") {
      const lid = props.root.getObjectByName("asset_nsf_stockpot_20qt_lid")!;
      expect(lid).toBeDefined();
      lid.visible = true;
      if (fault === "parked-lid" && tick === 0) lid.position.x += 0.4;
    }
    const support = (tool: string, holder: string, fixture: string) =>
      contacts.supportsPlacement(tool, holder, fixture);
    const report = adds.observe(b, a, f, dt, support)!;
    if (job === "broth" && preset === "p50" && ["tip", "empty", "level"].includes(report.phase)) {
      const nearby = contacts.world.gapsBetween(
        { agent: worker.id, link: "upper_arm_R" },
        { fixture: "vessel:stove-ladle-soup" },
        0.20,
      );
      for (const hit of nearby) armLadleGapM = Math.min(armLadleGapM, hit.gap_m);
    }
    expect(receipt.remainingDose.waterKg - report.remainingDose.waterKg).toBeLessThanOrEqual(
      2.2 * 3.785411784 / 60 * dt + 1e-12,
    );
    if (withdraw && palm.distanceTo(aim) < 0.014) {
      remainingWithHandAway ??= report.remainingDose.waterKg;
      expect(report.remainingDose.waterKg).toBe(remainingWithHandAway);
      expect(remainingWithHandAway).toBeGreaterThan(0.015);
      expect(report.valveTravelM).toBe(0);
      expect(report.flowKgS).toBe(0);
      handAwayFrames++;
    }
    expect(b.receiveSoupAddition(worker.id, report.received, report.spilled, report.complete)).toBe(true);
    if (first) expect(b.firstWater.complete).toBe(report.complete);
    receipt = report;
    for (const id of ["waterKg", "pasteKg", "seasoningKg", "beansKg"] as const) {
      const accounted = report.received[id] + report.spilled[id] + report.remainingDose[id] +
        report.airborne[id];
      expect(accounted).toBeCloseTo(dose[id], 9);
    }
    const moved = Object.values(report.received).reduce((n, v) => n + v, 0);
    if (moved > priorMass + 1e-10) {
      stuck = 0;
      priorMass = moved;
    }
    if (seq === 1 && f.phase !== "working") {
      expect(moved).toBe(0);
      expect(report.remainingDose).toEqual(dose);
      expect(adds.loadFor(worker.id)).toBeNull();
    }
    const load = adds.loadFor(worker.id);
    if (plan.held && load) {
      lifted = true;
      maximumWeightN = Math.max(maximumWeightN, load.kg * 9.80665);
    }
    if (report.complete) {
      returned = adds.loadFor(worker.id) === null;
      break;
    }
    if (covered && report.spilled[activeKey] > 0.03) break;
    if (fault === "lost-rest" && retainedAtLoss === null && report.received.beansKg > 0.03) {
      retainedAtLoss = report.remainingDose.beansKg;
      airborneAtLoss = report.airborne.beansKg;
      receivedAtLoss = report.received.beansKg;
      removeSaddle();
    } else if (retainedAtLoss !== null) {
      expect(report.remainingDose.beansKg).toBe(retainedAtLoss);
      expect(report.phase).toBe("seat");
      if (++unsupportedFrames === 24) break;
    }
    if (fault === "no-rest" && report.phase === "seat" && palm.distanceTo(plan.target) < 0.005) {
      expect(support(plan.toolId, worker.id, "vessel:soup-addition-tipping-rest")).toBe(false);
      if (++unsupportedFrames === 24) break;
    }
    if (++stuck > 270) {
      throw new Error(
        JSON.stringify({
          job,
          preset,
          key,
          goal,
          target: plan.target.toArray(),
          palm: palm.toArray(),
          root: f.root,
          receipt,
          contacts: r.contacts.slice(0, 3).map((
            c,
          ) => [c.a.agent, c.a.link, c.a.shape, c.b.fixture, c.b.shape, c.point, c.gap_m]),
        }),
      );
    }
    const duplicate = adds.observe(b, a, f, dt, support)!;
    expect(duplicate).toEqual(receipt);
    if (report.flowKgS > 0) {
      // Staff poses can be resampled between kitchen ticks.
      expect(adds.observe(b, a, { ...f, time_s: f.time_s + dt / 2 }, dt, support)).toEqual(receipt);
    }
    // A cook holding an already tilted, supported tin can stop moving. The
    // independent kitchen clock still carries the falling food and stove heat.
    b.advance(dt, [worker], "measured");
  }
  if (fault === "tray-on-rack") {
    expect(blockedTrayFrames).toBe(24);
    expect(receipt.phase).toBe("valve");
    expect(receipt.remainingDose).toEqual(dose);
    expect(receipt.received.waterKg).toBe(0);
    expect(receipt.flowKgS).toBe(0);
    expect(receipt.complete).toBe(false);
    return;
  }
  if (fault === "no-rest") {
    expect(unsupportedFrames).toBe(24);
    expect(receipt.received.beansKg + receipt.spilled.beansKg + receipt.airborne.beansKg).toBe(0);
    expect(receipt.remainingDose.beansKg).toBeCloseTo(recipe.beansDrainedKg, 9);
    expect(receipt.complete).toBe(false);
    return;
  }
  if (fault === "lost-rest") {
    expect(unsupportedFrames).toBe(24);
    expect(receipt.received.beansKg).toBeGreaterThan(0.03);
    expect(receipt.remainingDose.beansKg).toBeGreaterThan(0.05);
    expect(airborneAtLoss).toBeGreaterThan(0);
    expect(receipt.airborne.beansKg).toBeCloseTo(0, 9);
    expect(receipt.received.beansKg).toBeCloseTo(receivedAtLoss + airborneAtLoss, 9);
    expect(receipt.complete).toBe(false);
    return;
  }
  if (covered) {
    expect(receipt.received[activeKey]).toBe(0);
    expect(receipt.spilled[activeKey]).toBeGreaterThan(0.03);
    expect(receipt.complete).toBe(false);
    expect(b.soup.foodKg).toBe(initialFood);
    expect(b.soup.waterKg + b.soup.evaporatedKg).toBeCloseTo(initialWater, 9);
    return;
  }
  if (!receipt.complete) throw new Error(JSON.stringify({ job, preset, last, receipt, phases: [...phases] }));
  if (first) {
    expect(handAwayFrames).toBe(18);
    expect(receipt.peakFlowKgS).toBeCloseTo(2.2 * 3.785411784 / 60, 10);
    expect(receipt.flowKgS).toBe(0);
    expect([...phases]).toEqual(["valve", "press", "unpress"]);
    expect(receipt.received.waterKg).toBeCloseTo(recipe.firstWaterKg, 10);
    expect(receipt.received.pasteKg + receipt.received.seasoningKg + receipt.received.beansKg).toBe(0);
    expect(receipt.spilled.waterKg + receipt.airborne.waterKg + receipt.remainingDose.waterKg).toBe(0);
    expect(b.soup.waterKg + b.soup.evaporatedKg - initialWater).toBeCloseTo(recipe.firstWaterKg, 9);
    expect(b.soup.foodKg).toBe(initialFood);
    expect(adds.snapshot().broth.remainingDose.waterKg).toBe(recipe.brothWaterKg);
    return;
  }
  expect(bearingTouches).toBeGreaterThan(0);
  expect(maximumWeightN).toBeCloseTo(
    9.80665 *
      (job === "broth"
        ? 0.12 + recipe.tomatoPasteKg + recipe.beefBaseAndSeasoningKg
        : 0.16 + recipe.beansDrainedKg),
    8,
  );
  expect(receipt.peakGrossWeightN).toBeCloseTo(maximumWeightN, 8);
  expect(receipt.peakGravityMomentNm).toBeGreaterThan(0.05);
  expect(receipt.peakGravityMomentNm).toBeLessThan(maximumWeightN * 0.4);
  expect(receipt.bearingContacts).toBeGreaterThan(0);
  expect(receipt.peakLinerCompressionM).toBeGreaterThan(0);
  expect(receipt.peakLinerCompressionM).toBeLessThanOrEqual(0.000451);
  expect(receipt.peakStaticBearingVerticalN).toBeGreaterThan(0);
  expect(receipt.peakStaticGripTangentialN).toBeGreaterThan(0);
  expect(lifted && returned).toBe(true);
  expect([...phases]).toEqual(
    expect.arrayContaining([
      "pickup",
      "lift",
      "over",
      "seat",
      "tip",
      "empty",
      "level",
      "return",
      "park",
      "clear",
    ]),
  );
  expect(receipt.spilled).toEqual({ waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 });
  expect(receipt.complete).toBe(true);
  if (job === "broth") {
    if (preset === "p50") {
      // A 42 mm clearance in this straight approach became actual upper-arm
      // contact after the cook walked in from the board. Leave the full 50 mm
      // staff arrival radius beside the parked steel during the entire tip.
      expect(Number.isFinite(armLadleGapM)).toBe(true);
      expect(armLadleGapM).toBeGreaterThan(0.05);
    }
    expect(receipt.received.waterKg).toBeCloseTo(recipe.brothWaterKg, 9);
    expect(receipt.received.pasteKg).toBeCloseTo(recipe.tomatoPasteKg, 9);
    expect(receipt.received.seasoningKg).toBeCloseTo(recipe.beefBaseAndSeasoningKg, 9);
    expect(receipt.received.beansKg).toBe(0);
    expect(b.soup.waterKg + b.soup.evaporatedKg - initialWater).toBeCloseTo(recipe.brothWaterKg, 8);
    expect(b.soup.foodKg - initialFood).toBeCloseTo(recipe.tomatoPasteKg + recipe.beefBaseAndSeasoningKg, 8);
  } else {
    expect(receipt.received.beansKg).toBeCloseTo(recipe.beansDrainedKg, 9);
    expect(receipt.received.waterKg + receipt.received.pasteKg + receipt.received.seasoningKg).toBe(0);
    expect(b.soup.foodKg - initialFood).toBeCloseTo(recipe.beansDrainedKg, 8);
  }
  expect(b.lots[job === "broth" ? "base" : "beans"].kg).toBeCloseTo(0, 9);
  console.info(
    JSON.stringify({
      job,
      preset,
      bearingTouches,
      minimumGapM,
      minimumNormalZ,
      armLadleGapM: Number.isFinite(armLadleGapM) ? armLadleGapM : null,
      received: receipt.received,
      peakGrossWeightN: receipt.peakGrossWeightN,
      peakGravityMomentNm: receipt.peakGravityMomentNm,
      peakStaticBearingVerticalN: receipt.peakStaticBearingVerticalN,
      peakStaticGripTangentialN: receipt.peakStaticGripTangentialN,
    }),
  );
}

for (const hz of [30, 32]) {
  test(`the P95 clears the speed rack and delivers and returns the broth sources at ${hz} Hz`, () =>
    transfer("broth", "p95", undefined, undefined, hz, true), 120_000);
  test(`p05 physically delivers and returns the broth sources at ${hz} Hz`, () =>
    transfer("broth", "p05", undefined, undefined, hz), 120_000);
  test(`p05 physically delivers and returns the bean tin at ${hz} Hz`, () =>
    transfer("beans-in", "p05", undefined, undefined, hz), 120_000);
  test(`p05 cannot keep pouring beans after losing the saddle at ${hz} Hz`, () =>
    transfer("beans-in", "p05", "lost-rest", undefined, hz), 120_000);
}
for (const job of ["broth", "beans-in"] as const) {
  for (const preset of ["p50", "p95"] as const) {
    test(
      preset + " physically delivers and returns the " + job + " sources in the equipped kitchen",
      () => transfer(job, preset),
      120_000,
    );
  }
}
test("the P50 cannot open the broth tap with the empty GN still resting beside it", () =>
  transfer("broth", "p50", "tray-on-rack"), 120_000);
test(
  "the closed stockpot rejects metered water and keeps the broth step open",
  () => transfer("broth", "p50", "lid"),
  120_000,
);
test(
  "falling beans striking the lid are counted as spilled and never heat the soup",
  () => transfer("beans-in", "p95", "lid"),
  120_000,
);
test(
  "a tin held over the pot cannot tip on a missing steel saddle",
  () => transfer("beans-in", "p95", "no-rest"),
  120_000,
);
test(
  "losing the saddle mid-pour preserves the remaining source mass and lets airborne beans land",
  () => transfer("beans-in", "p95", "lost-rest"),
  120_000,
);
test(
  "the staffed pot filler closes when released, finishing the half cup and later 13 cups independently",
  async () => {
    const room: { props?: MealProps; batch?: KitchenMealService } = {};
    await transfer("soup-water", "p50", undefined, room);
    await transfer("broth", "p50", undefined, room);
    const faucet = room.props?.soupAdditions;
    if (!faucet) throw new Error("Both charges must use the equipped kitchen's same pot filler");
    const both = faucet.snapshot();
    expect(both.firstWater.received.waterKg + both.broth.received.waterKg).toBeCloseTo(
      recipe.firstWaterKg + recipe.brothWaterKg,
      9,
    );
    expect(both.firstWater.complete && both.broth.complete).toBe(true);
    faucet.reset();
    expect(faucet.snapshot().firstWater.remainingDose.waterKg).toBe(recipe.firstWaterKg);
    expect(faucet.snapshot().broth.remainingDose.waterKg).toBe(recipe.brothWaterKg);
    expect(faucet.snapshot().firstWater.received.waterKg + faucet.snapshot().broth.received.waterKg).toBe(0);
    faucet.stockEmpty();
    expect(faucet.snapshot().firstWater.flowKgS).toBe(0);
    expect(faucet.root.getObjectByName("metered potable water")?.visible).toBe(false);
  },
  120_000,
);
test(
  "the half cup striking a closed pot cannot start the vegetable simmer",
  () => transfer("soup-water", "p95", "lid"),
  120_000,
);
test(
  "water and beans enter the 20 qt kettle while its solid lid is parked beside it",
  async () => {
    await transfer("soup-water", "p50", "parked-lid");
    await transfer("beans-in", "p95", "parked-lid");
  },
  120_000,
);

test("a whole bean grazing the raised original lid stops before it reaches the inlet", async () => {
  const batch = new KitchenMealService(st, lab, "human");
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const pot = props.physical(batch).find((p) => p.id === "stockpot-soup")!.mesh;
  const opening = stockpotOpening(pot, "20qt"), inlet = new StockpotInlet(pot, opening);
  const lid = opening.lid;
  lid.visible = true;
  lid.position.y += .20;
  inlet.update();
  const box = new Box3().setFromObject(lid, true), edge = new Vector3(-Infinity, 0, 0), p = new Vector3();
  lid.traverse((n) => {
    if (!(n instanceof Mesh)) return;
    const positions = n.geometry.getAttribute("position");
    for (let i = 0; i < positions.count; i++) {
      p.fromBufferAttribute(positions, i).applyMatrix4(n.matrixWorld);
      if (p.x > edge.x) edge.copy(p);
    }
  });
  const radius = .007;
  for (const [gap, hits] of [[radius / 2, true], [radius * 1.5, false]] as const) {
    const from = new Vector3(edge.x + gap, box.max.y + .02, edge.z), to = from.clone();
    to.y = box.min.y - .025;
    expect(to.y).toBeGreaterThan(opening.mouth.y);
    const passage = inlet.trace(
      {},
      from,
      to,
      new Vector3(1, 0, 0),
      new Vector3(0, 0, 1),
      radius,
      false,
      1 / 30,
    );
    expect(passage).toEqual({ received: 0, lost: Number(hits), finished: hits });
  }
});

test("a slanting jet crosses the same measured soup rim at coarse and optical step sizes", async () => {
  const batch = new KitchenMealService(st, lab, "human");
  const props = await MealProps.load(st, (id) => model("meal/" + id + ".glb"));
  const pot = props.physical(batch).find((p) => p.id === "stockpot-soup")!.mesh;
  const opening = stockpotOpening(pot, "20qt"), inlet = new StockpotInlet(pot, opening);
  opening.lid.visible = false;
  inlet.update();
  const vertices = opening.body.geometry.getAttribute("position"), inner: Vector3[] = [];
  for (let i = 0; i < vertices.count; i++) {
    const at = opening.body.localToWorld(new Vector3().fromBufferAttribute(vertices, i));
    const radius = Math.hypot(at.x - opening.mouth.x, at.z - opening.mouth.z);
    if (Math.abs(radius - .955 * opening.radius) < 1e-5) inner.push(at);
  }
  const throat = Math.max(...inner.map((p) => p.y));
  const edge = inner.filter((p, i) =>
    Math.abs(p.y - throat) < 1e-5 && !inner.slice(0, i).some((q) => q.distanceToSquared(p) < 1e-12)
  )
    .sort((p, q) =>
      Math.atan2(p.z - opening.mouth.z, p.x - opening.mouth.x) -
      Math.atan2(q.z - opening.mouth.z, q.x - opening.mouth.x)
    );
  expect(edge).toHaveLength(20);
  const midpoint = edge[0]!.clone().lerp(edge[1]!, .5);
  const normal = new Vector3(midpoint.x - opening.mouth.x, 0, midpoint.z - opening.mouth.z).normalize();
  const g = 9.80665, h = .04, vy = -.16, vx = .5;
  const crossingTime = (vy + Math.sqrt(vy * vy + 2 * g * h)) / g;
  for (const [offset, expected] of [[-.008, 1], [0, .5], [.008, 0]] as const) {
    const start = midpoint.clone().addScaledVector(normal, offset - vx * crossingTime);
    start.y += h;
    const at = (t: number) => {
      const p = start.clone().addScaledVector(normal, vx * t);
      p.y += vy * t - g * t * t / 2;
      return p;
    };
    for (const dt of [1 / 8, 1 / 32, 1 / 240]) {
      const passage = {};
      let received = 0, lost = 0;
      for (let t = 0; t < .14; t += dt) {
        const part = inlet.trace(
          passage,
          at(t),
          at(t + dt),
          new Vector3(1, 0, 0),
          new Vector3(0, 0, 1),
          .0045,
          true,
          dt,
        );
        received += part.received;
        lost += part.lost;
        if (part.finished) break;
      }
      expect(received).toBe(expected);
      expect(received + lost).toBe(1);
    }
  }
});
