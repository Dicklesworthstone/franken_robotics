import { expect, test } from "bun:test";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { type Group, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import * as twin from "../static/kitchen/twin/frob_kitchen_twin.js";
import * as cold from "../static/kitchen/twin/frob_kitchen_cold.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { SHIFT_FLOOR_ZONES } from "./kitchen/floor_zones";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import {
  KitchenMealService,
  mealStations,
  type MealWorker,
  minestroneIngredients,
} from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import type { SoupAdditionReceipt } from "./kitchen/meal_soup_additions";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { DelayedWorldPhysics } from "./kitchen/shift_record";
import { SpatialContactWorld, poseFromThreeMatrix } from "./kitchen/spatial_contacts";
import { WorldFleet } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";

const dir = new URL("../static/kitchen/", import.meta.url);
const file = (p: string) => Bun.file(new URL(p, dir));
const loader = new GLTFLoader();
const model = async (p: string) => (await loader.parseAsync(await file(p).arrayBuffer(), "")).scene;
const manifest = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
const stations = mealStations(manifest.fixtures);
const room = manifestFromKitchenFiles(
  await file("assets/commissary_catering_3200.site_metadata.json").json(),
  manifest,
);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, m: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", dir).href);

const runBun = promisify(execFile);
test("an available cook takes the direct pasta valve stroke and G1 covers an occupied cook", async () => {
  engine.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const position = stations.pasta.approach;
  const g1: MealWorker = {id:"right-palm", role:"humanoid", archetype:"g1", tool:"palm-support", position};
  const cook: MealWorker = {id:"line", role:"cook", position};
  for (const [human, hand, selected] of [
    [true, "palm-support", cook.id], [false, "palm-support", g1.id], [false, null, undefined],
  ] as const) {
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid", "minestrone", "storage");
    batch.advance(1/30, [{...g1, tool:hand}, {...cook, available:human}], "measured", ["board","cooler","pantry","sink","soup"]);
    expect([...batch.assignments.values()].find(a => a.id === "water")?.worker).toBe(selected);
  }
});

test("G1 fills the pasta kettle from storage and leaves the range with the valve closed", async () => {
  const { stdout } = await runBun(process.execPath, [
    new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
    "--mode", "one-cook-g1", "--menu", "minestrone", "--opening", "storage",
    "--job", "water", "--seconds", "150", "--interval", "60",
  ], { timeout: 240000 });
  const end = JSON.parse(stdout.trimEnd().split("\n").at(-1)!);
  expect(end.history).toContainEqual(expect.objectContaining({id: "water", worker: "g1-01"}));
  const control = end.fixedControls.find((c: {job: string}) => c.job === "water");
  expect(control).toMatchObject({worker: "g1-01", released: true});
  expect(control.workTicks).toBeGreaterThan(1000);
  expect(control.clearTicks).toBeGreaterThan(0);
  expect(control.deepestM).toBeGreaterThanOrEqual(-.002001);
  expect(control.deepestM).toBeLessThan(0);
  expect(end.pastaFill.receivedKg).toBeCloseTo(minestroneIngredients.pastaWaterKg, 10);
  expect(end.pastaFill.peakFlowKgS).toBeGreaterThan(0);
  expect(end.pastaFill.valveTravelM + end.pastaFill.airborneKg + end.pastaFill.spilledKg).toBe(0);
}, 250000);

test("a guard and an off-axis G1 palm leave the pasta valve shut", async () => {
  const name = "a guard and an off-axis G1 palm leave the pasta valve shut";
  if (process.env.FROB_G1_FAUCET_TEST !== "1") {
    await runBun(process.execPath, ["test", "-t", name, import.meta.path], {
      env: { ...process.env, FROB_G1_FAUCET_TEST: "1" }, timeout: 95000,
    });
    return;
  }
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  engine.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  for (const condition of ["guard", "miss", "opposite hand"] as const) {
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid", "minestrone", "storage");
    const props = await MealProps.load(stations, name => model("meal/" + name + ".glb"));
    props.update(batch);
    const kitchen = await model("assets/commissary_catering_3200.glb"), shell = manifest.room_shell;
    const contacts = new ServiceContacts(kitchen, createKitchenMovers(kitchen, manifest),
      addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m), manifest.fixtures);
    const packet = new CommissaryFleetController(room, "service").snapshot();
    const robot = packet.robots.find(r => r.archetype_id === "g1")!;
    packet.robots = [robot];
    const cad = new KitchenCadFleet(), sync = () => cad.sync(packet.robots, robot.id, null, false);
    const filler = props.pastaFiller, dose = minestroneIngredients.pastaWaterKg, dt = 1/30;
    sync();
    const plan = () => filler.robotPlan(robot.id, stations.pasta, cad, dose)!;
    const first = plan();
    robot.pose_blender_m = {...robot.pose_blender_m, x: first.stand[0], y: first.stand[1], yaw: first.yaw};
    sync();
    if (condition === "guard") {
      const cap = props.root.getObjectByName("pasta-filler")!.getObjectByName("control_touch")!.getWorldPosition(new Vector3());
      contacts.world.addFixture("pasta valve guard", [{node:"plate", shape:{
        kind:"box", c:[cap.x - .08, -cap.z, cap.y], half:[.012,.13,.13],
      }}]);
    }
    let hardStops = 0, pressedByRight = 0, finalApproach = 0;
    for (let i = 0; i < 600; i++) {
      const next = plan(), from = robot.pose_blender_m;
      const target = next.target.clone();
      if (next.key.endsWith("/3")) {
        finalApproach++;
        if (condition === "miss") target.z += .15;
      }
      const delta = new Vector3(next.stand[0] - from.x, 0, next.stand[1] - from.y).clampLength(0, .12 * dt);
      const to = {...robot, pose_blender_m:{...from, x:from.x+delta.x, y:from.y+delta.z}};
      let prior = cad.saveWorkGrip(robot.id);
      contacts.resolve(cad, packet, {...packet, robots:[to]}, [], (state, advance) => {
        cad.sync(state.robots, robot.id, null, false);
        if (advance) cad.setWorkTarget(robot.id,target,.024,dt,undefined,next.contactMotion);
        else prior = cad.saveWorkGrip(robot.id);
      }, props.physical(batch), new Map([[robot.id,"pasta-filler"]]), dt, []);
      const accepted = contacts.last!.agents.get(robot.id)!;
      if (accepted.contacts.some(c => c.b.fixture === "pasta valve guard")) hardStops++;
      cad.restoreWorkGrip(robot.id, prior, accepted.fraction);
      robot.pose_blender_m = {...from, x:from.x+delta.x*accepted.fraction,y:from.y+delta.z*accepted.fraction};
      sync();
      filler.observeApproach(robot.id, stations.pasta, cad, dose);
      const touch = contacts.grasp.pastaPalmContact(robot.id);
      if (filler.robotTouch(robot.id, cad, touch)) pressedByRight++;
      // Plant an opposite-hand report at the same contact point while the real right palm compresses the cap.
      filler.advance(dt, filler.robotTouch(robot.id, cad, condition === "opposite hand" && touch
        ? {...touch, a:{...touch.a, link:"left.hand"}} : touch), dose);
    }
    if (condition === "guard") expect(hardStops).toBeGreaterThan(0);
    else expect(finalApproach).toBeGreaterThan(30);
    if (condition === "opposite hand") expect(pressedByRight).toBeGreaterThan(30);
    else expect(pressedByRight).toBe(0);
    expect(filler.snapshot().drawnKg + filler.snapshot().peakValveTravelM).toBe(0);
  }
}, 100000);

test("G1 draws the first kettle charge during a native mixed shift from storage", async () => {
  const { stdout } = await runBun(process.execPath, [
    new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
    "--mode",
    "hybrid",
    "--opening",
    "storage",
    "--job",
    "soup-water",
    "--seconds",
    "580",
    "--interval",
    "120",
  ], { timeout: 260000 });
  const last = stdout.trimEnd().split("\n").at(-1) ?? "";
  let end: {
    history: { id: string; worker: string }[];
    boardTrip: {
      worker: string; opposedAtSink: boolean; carriedTicks: number; opposedTicks: number;
      support: { b: { fixture: string } }; departureGapM: number;
    };
    soupAdditions: { firstWater: SoupAdditionReceipt };
    g1ValveClear: boolean;
  };
  try {
    end = JSON.parse(last);
  } catch (cause) {
    throw new Error("Missing final kitchen receipt: " + last.slice(-500), { cause });
  }
  expect(end.history).toContainEqual(expect.objectContaining({ id: "board", worker: "optimus-01" }));
  expect(end.boardTrip).toMatchObject({worker: "optimus-01", opposedAtSink: true,
    support: {b: {fixture: "fx_board_prep_1"}}});
  expect(end.boardTrip.carriedTicks).toBeGreaterThan(30);
  expect(end.boardTrip.opposedTicks).toBe(end.boardTrip.carriedTicks);
  expect(end.boardTrip.departureGapM).toBeGreaterThan(0);
  expect(end.history).toContainEqual(expect.objectContaining({ id: "soup-water", worker: "g1-01" }));
  expect(end.g1ValveClear).toBe(true);
  const water = end.soupAdditions.firstWater;
  expect(water.complete).toBe(true);
  expect(water.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 10);
  expect(water.peakValveTravelM).toBeGreaterThan(0);
  expect(water.peakFlowKgS).toBeCloseTo(2.2 * 3.785411784 / 60 * water.peakValveTravelM / 0.015, 8);
  expect(water.peakJetDynamicPressurePa).toBeGreaterThan(0);
  expect(water.jetDynamicPressurePa + water.valveTravelM + water.airborne.waterKg + water.spilled.waterKg)
    .toBe(0);
}, 270000);

for (const condition of ["open", "guarded", "covered", "off-axis", "diagonal"] as const) {
  const name = condition === "diagonal" ? "G1 meters a diagonal soup-valve approach when its rubber reaches the face" :
    "G1 meters the real soup valve with the kettle " + condition;
  test(name, async () => {
    // The same process also tests the product's response to an absent OEM CAD
    // pack. Keep the decoded geometry local to this fixture.
    if (process.env.FROB_G1_FAUCET_TEST !== "1") {
      await runBun(process.execPath, ["test", "-t", name, import.meta.path], {
        env: { ...process.env, FROB_G1_FAUCET_TEST: "1" },
        timeout: 100000,
      });
      return;
    }
    await MeshoptDecoder.ready;
    addPack(
      "g1",
      new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()),
      MeshoptDecoder,
    );
    engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
    const batch = new KitchenMealService(stations, measureKitchenLab(engine), "hybrid");
    const props = await MealProps.load(stations, (name) => model("meal/" + name + ".glb"));
    props.update(batch);
    const adds = props.soupAdditions,
      kitchen = await model("assets/commissary_catering_3200.glb"),
      shell = manifest.room_shell;
    const contacts = new ServiceContacts(
      kitchen,
      createKitchenMovers(kitchen, manifest),
      addRichKitchenProps(new Scene(), shell.width_m, shell.depth_m, shell.ceiling_height_m),
      manifest.fixtures,
    );
    adds.connectBearings(contacts.world);
    const fleet = new CommissaryFleetController(room, "service"), packet = fleet.snapshot();
    const robot = packet.robots.find((r) => r.archetype_id === "g1")!;
    packet.robots = [robot];
    const cad = new KitchenCadFleet(), palm = new Vector3(), rotation = new Quaternion();
    const sync = () => cad.sync(packet.robots, robot.id, null, false);
    sync();
    expect(cad.workToolKind(robot.id)).toBe("palm-support");
    let report = adds.snapshot().firstWater;
    const worker: MealWorker = {
      id: robot.id,
      role: "humanoid",
      archetype: "g1",
      tool: cad.workToolKind(robot.id),
      position: stations.soup.approach,
      atDock: () => true,
      handReady: (a) => a.id !== "soup-water" || report.complete,
    };
    const chef: MealWorker = {
      id: "chef-prep",
      role: "cook",
      position: stations.board.approach,
      atDock: () => true,
    };
    // Advance recipe prerequisites to the handoff, then use measured receiving,
    // the real contact world, and accepted joint motion for this entire operation.
    for (let t = 0; t < 5000 && batch.assignments.get(robot.id)?.id !== "soup-water"; t++) {
      batch.advance(1, [worker, chef]);
    }
    const assignment = batch.assignments.get(robot.id)!;
    expect(assignment.id).toBe("soup-water");
    const initialWater = batch.soup.waterKg + batch.soup.evaporatedKg;
    props.update(batch);
    const first = adds.robotValvePlan(batch, assignment, cad)!;
    robot.pose_blender_m = {
      ...robot.pose_blender_m,
      x: first.stand[0],
      y: first.stand[1],
      yaw: first.yaw,
      pitch: 0,
      roll: 0,
    };
    sync();
    const dt = 1 / 30, button = adds.plan(batch, assignment, "g1")?.target;
    if (!button) throw new Error("Missing soup valve target for the assigned G1");
    if (condition === "guarded") {
      contacts.world.addFixture("closed-lever-guard", [{
        node: "guard",
        shape: { kind: "box", c: [button.x - 0.085, -button.z, button.y], half: [0.012, 0.10, 0.10] },
      }]);
    } else if (condition === "covered") {
      const lid = props.root.getObjectByName("asset_nsf_stockpot_20qt_lid");
      if (!lid) throw new Error("Missing stockpot lid");
      lid.visible = true;
    }
    const open = condition === "open" || condition === "off-axis" || condition === "diagonal";
    const across = new Vector3(Math.sin(stations.soup.yaw), 0, Math.cos(stations.soup.yaw));
    let guardBlocks = 0, pressedFrames = 0, heldAfterDose = 0, firstBoundsTouch = false;
    let dryTicks = 0, dryShapes: [number, number] | undefined, retreated = false, clearedAcross = false;
    let meteringTicks = 0, atOffset = false;
    for (let i = 0; i < 1800 && !report.complete; i++) {
      const next = adds.robotValvePlan(batch, assignment, cad)!;
      const target = next.target.clone();
      if (condition === "off-axis" || condition === "diagonal") {
        if (next.key.endsWith("/retract")) {
          expect(condition).toBe("off-axis");
          expect(atOffset).toBe(true);
          expect(dryTicks).toBeGreaterThanOrEqual(9);
          retreated = true;
        }
        if (next.key.endsWith("/align") && !clearedAcross) {
          expect(retreated).toBe(true);
          if (!dryShapes) throw new Error("Missing the original dry palm and plunger pair");
          const gaps = contacts.world.gapsBetween(
            {agent: robot.id, link: "right.hand", shape: [dryShapes[0]]},
            {fixture: "vessel:soup-addition-water-valve", shape: [dryShapes[1]]}, 0.12);
          expect(gaps.length).toBe(1);
          expect(gaps[0]!.gap_m).toBeGreaterThan(0.020);
          expect(report.peakFlowKgS + report.airborne.waterKg + report.received.waterKg).toBe(0);
          clearedAcross = true;
        }
        // A diagonal approach can touch the 28 mm button before the wrist finishes its
        // transverse travel. For the actual miss, establish the 26 mm offset first.
        if (!retreated && report.phase === "valve" && next.key.endsWith("/g1/4")) {
          expect(cad.readToolFrame(robot.id, palm, rotation)).toBe(true);
          const lead = palm.distanceTo(target);
          target.copy(next.goal).addScaledVector(across, -0.026).sub(palm);
          const remainingAcross = target.dot(across);
          if (Math.abs(remainingAcross) < 0.001) atOffset = true;
          if (condition === "off-axis" && !atOffset) target.copy(across).multiplyScalar(remainingAcross);
          target.clampLength(0, lead).add(palm);
        }
      }
      const from = robot.pose_blender_m;
      expect(walk.clear([from.x, from.y], next.stand)).toBe(true);
      const toward = new Vector3(next.stand[0] - from.x, 0, next.stand[1] - from.y).clampLength(0, 0.12 * dt);
      const proposed = { ...robot, pose_blender_m: { ...from, x: from.x + toward.x, y: from.y + toward.z } };
      adds.prepareRobotValve(assignment, cad);
      let prior = cad.saveWorkGrip(robot.id);
      contacts.resolve(
        cad,
        packet,
        { ...packet, robots: [proposed] },
        [],
        (state, advance) => {
          cad.sync(state.robots, robot.id, null, false);
          if (!advance) {
            prior = cad.saveWorkGrip(robot.id);
            return;
          }
          if (!open || report.phase !== "unpress" || heldAfterDose >= 12) {
            cad.setWorkTarget(robot.id, target, 0.024, dt, undefined, next.contactMotion);
          }
        },
        props.physical(batch),
        new Map(),
        dt,
        [],
      );
      const accepted = contacts.last?.agents.get(robot.id);
      if (!accepted) throw new Error("The CCD resolver did not return the G1 hand and chassis");
      cad.restoreWorkGrip(robot.id, prior, accepted.fraction);
      robot.pose_blender_m = {
        ...from,
        x: from.x + toward.x * accepted.fraction,
        y: from.y + toward.z * accepted.fraction,
      };
      sync();
      expect(cad.readToolFrame(robot.id, palm, rotation)).toBe(true);
      batch.advance(dt, [worker], "measured");
      const previous = report;
      report = adds.observeRobotWater(batch, assignment, cad, dt)!;
      expect(adds.observeRobotWater(batch, assignment, cad, dt)).toEqual(report);
      expect(batch.receiveSoupAddition(robot.id, report.received, report.spilled, report.complete)).toBe(
        true,
      );
      expect(previous.remainingDose.waterKg - report.remainingDose.waterKg).toBeLessThanOrEqual(
        2.2 * 3.785411784 / 60 * dt + 1e-12,
      );
      expect(report.flowKgS * dt).toBeCloseTo(
        previous.remainingDose.waterKg - report.remainingDose.waterKg,
        12,
      );
      const usable = accepted.touches.filter((c) =>
        c.a.agent === robot.id && c.a.link === "right.hand" &&
        c.b.fixture === "vessel:soup-addition-water-valve" && c.compliant
      );
      if (!retreated && report.peakValveTravelM === 0) {
        const rim = usable.find((c) => c.gap_m <= contacts.world.skin);
        if (rim) {
          dryTicks++;
          dryShapes = [rim.a.shape, rim.b.shape];
        } else dryTicks = 0;
      }
      if (
        usable.some((c) => c.gap_m < 0) && report.peakValveTravelM === 0
      ) {
        firstBoundsTouch = true;
      }
      if (report.valveTravelM > 0) {
        expect(usable.some((c) => c.gap_m < 0)).toBe(true);
        expect(report.valveTravelM).toBeLessThanOrEqual(0.015);
        if (condition === "off-axis") expect(clearedAcross).toBe(true);
        if (condition === "diagonal" && previous.peakValveTravelM === 0) {
          const acrossAtContact = palm.clone().sub(next.goal).dot(across);
          expect(acrossAtContact).toBeLessThan(-0.014);
          expect(acrossAtContact).toBeGreaterThan(-0.025);
        }
        if (report.flowKgS > 0 && report.valveTravelM >= 0.0015 && report.valveTravelM <= 0.0017) {
          meteringTicks++;
        }
        pressedFrames++;
      }
      if (open && previous.phase === "unpress" && heldAfterDose < 12) {
        expect(report.complete).toBe(false);
        expect(report.flowKgS).toBe(0);
        expect(report.valveTravelM).toBeGreaterThan(0);
        heldAfterDose++;
      }
      if (condition === "guarded" && accepted.contacts.some((c) => c.b.fixture === "closed-lever-guard")) {
        expect(accepted.fraction).toBeLessThan(1);
        if (++guardBlocks >= 12) break;
      }
      if (
        condition === "covered" && report.spilled.waterKg >= minestroneIngredients.firstWaterKg - 1e-10
      ) break;
      if (i === 1799) {
        throw new Error(
          JSON.stringify({
            stand: next.stand,
            root: robot.pose_blender_m,
            button: button.toArray(),
            palm: palm.toArray(),
            key: next.key,
            report,
            contacts: accepted.contacts.map(
              (c) => [c.a.link, c.a.shape, c.b.fixture, c.b.shape, c.gap_m, c.normal],
            ),
            pad: contacts.world.gapsBetween(
              { agent: robot.id, link: cad.saveWorkGrip(robot.id)?.hand === 1 ? "left.hand" : "right.hand" },
              { fixture: "vessel:soup-addition-water-valve" },
              0.15,
            ).map((c) => [c.a.link, c.a.shape, c.b.shape, c.gap_m, c.normal]),
          }),
        );
      }
    }
    if (condition === "guarded") {
      expect(guardBlocks).toBe(12);
      expect(
        report.peakValveTravelM + report.peakFlowKgS + report.airborne.waterKg + report.received.waterKg +
          report.spilled.waterKg,
      ).toBe(0);
      expect(report.remainingDose.waterKg).toBe(minestroneIngredients.firstWaterKg);
      expect(report.complete).toBe(false);
      return;
    }
    expect(pressedFrames).toBeGreaterThan(12);
    expect(firstBoundsTouch).toBe(true);
    expect(meteringTicks).toBeGreaterThan(30);
    if (condition === "off-axis") expect(clearedAcross).toBe(true);
    expect(report.peakValveTravelM).toBeGreaterThan(0);
    expect(report.peakValveTravelM).toBeLessThanOrEqual(0.015);
    expect(report.peakFlowKgS).toBeCloseTo(2.2 * 3.785411784 / 60 * report.peakValveTravelM / 0.015, 5);
    expect(report.peakJetDynamicPressurePa).toBeCloseTo(
      500 * (report.peakFlowKgS / (1000 * Math.PI * 0.0045 ** 2)) ** 2,
      8,
    );
    expect(adds.snapshot().broth.remainingDose.waterKg).toBe(minestroneIngredients.brothWaterKg);
    if (condition === "covered") {
      expect(report.complete).toBe(false);
      expect(report.spilled.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
      expect(report.received.waterKg + report.remainingDose.waterKg + report.airborne.waterKg).toBe(0);
      expect(batch.soup.waterKg + batch.soup.evaporatedKg).toBeCloseTo(initialWater, 9);
      return;
    }
    expect(heldAfterDose).toBe(12);
    expect(report.complete).toBe(true);
    expect(report.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
    expect(report.valveTravelM).toBe(0);
    expect(report.remainingDose.waterKg + report.spilled.waterKg + report.airborne.waterKg).toBe(0);
    expect(batch.soup.waterKg + batch.soup.evaporatedKg - initialWater).toBeCloseTo(
      minestroneIngredients.firstWaterKg,
      9,
    );
    batch.advance(dt, [worker], "measured");
    expect(batch.history.some((h) => h.worker === robot.id && h.id === "soup-water")).toBe(true);
  }, 110000);
}

async function fittedSoupRange() {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  expect(await initKitchenWasm()).toBeTruthy();
  engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  twin.initSync({ module: await file("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  cold.initSync({ module: await file("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  const lab = withColdChain(withRangeBurners(measureKitchenLab(engine), twin), cold);
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
  const modelBytes = await file("assets/commissary_catering_3200.glb").arrayBuffer();
  const hardwareBytes = await file("fixtures/equipment_contacts.glb").arrayBuffer();
  return async () => {
    const kitchen = (await loader.parseAsync(modelBytes.slice(0), "")).scene;
    const hardware = (await loader.parseAsync(hardwareBytes.slice(0), "")).scene;
    installEquipmentContacts(kitchen, manifest, hardware);
    const scene = new Scene();
    scene.add(kitchen);
    const movers = createKitchenMovers(kitchen, manifest);
    scene.add(movers.rack);
    const shell = manifest.room_shell;
    const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
    const contacts = new ServiceContacts(kitchen, movers, equipment, manifest.fixtures);
    const cadFleet = new KitchenCadFleet();
    scene.add(cadFleet.group);
    const controller = new CommissaryFleetController(room, "service");
    const props = await MealProps.load(stations, (id) => model(`meal/${id}.glb`));
    const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, rigs, lab, props);
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    for (const id of ["board-setup", "produce", "base", "dry", "water", "wash", "board", "beans", "knife", "pasta-in"] as const) {
      batch.completed.add(id);
    }
    batch.history.push({ id: "knife", worker: "chef-line", atS: 100 });
    batch.lots.produce.at = "board";
    batch.lots.produce.holder = null;
    batch.lots.beans.at = "soup";
    batch.lots.beans.holder = null;
    batch.lots["dry-pasta"].at = "pasta";
    batch.lots["dry-pasta"].holder = null;

    cell.start("hybrid", "minestrone", batch);
    return {controller, cadFleet, props, cell, contacts, batch};
  };
}

const stepTest = "G1 side-steps to the soup valve on planted feet with delayed world feedback";
test(stepTest, async () => {
  if (process.env.FROB_G1_VALVE_WORLD_TEST !== "1") {
    await runBun(process.execPath, ["test", "-t", stepTest, import.meta.path], {
      env: {...process.env, FROB_G1_VALVE_WORLD_TEST: "1"}, timeout: 240000,
    });
    return;
  }
  const range = await fittedSoupRange();
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({module: await file("world/frob_kitchen_world_bg.wasm").arrayBuffer()});
  const fixtures = await file("world/fixture_twins.json").json();
  const idle = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
  for (const hz of [30, 32]) for (const start of ["aisle", "centred", "guarded", "offset", "early"]) {
    const guarded = start === "guarded";
    const {controller, cadFleet, props, cell, contacts, batch} = await range();
    const fleet = new WorldFleet(bindings, worldRobotModels(), fixtures,
      start === "aisle" ? {floorZones: SHIFT_FLOOR_ZONES} : {});
    const dt = 1 / hz, id = "g1-01";
    const robot = controller.robots.find(r => r.id === id);
    if (!robot) throw new Error("Missing G1 in the hybrid roster");
    controller.robots = [robot];
    // Start on the aisle side of the range. From here the simulated
    // legs and accepted arm motion must deliver the entire stroke.
    // From storage with live readback the palm can arrive while the
    // feet are still 43 mm south of the aisle station.
    // The early wet delivery exposed a second approach at t=404.03 s.
    // The three-tick wet run arrives from the side at t=435.03 s.
    robot.pose.t = start === "aisle" ? [13.552, 7.637, 0] : start === "early" ? [13.7426, 7.5429, 0] :
      start === "offset" ? [13.7447, 7.5404, 0] : [13.751, 7.583, 0];
    robot.yaw_rad = Math.PI / 2;
    robot.pose.q = [0, 0, Math.SQRT1_2, Math.SQRT1_2];
    controller.useWorldPhysics(start === "offset" || start === "early" ? fleet :
      new DelayedWorldPhysics(fleet, start === "aisle" ? 3 : 1));
    controller.armPosture = worker => cadFleet.workArmAngles(worker);
    let packet = controller.snapshot(), hits = 0, arrived = false, installed = false;
    cadFleet.sync(packet.robots, id, null, false);
    let metered = 0, firstWet = Infinity, lastWet = -Infinity, firstDockDistance: number | undefined;
    const steps: number[] = [];
    try {
      // Include the walk from the aisle and the entire withdrawal.
      for (let tick = 0; tick < (start === "aisle" ? 75 : 45) * hz; tick++) {
        cell.beforeStep(dt, packet);
        const job = batch.assignments.get(id);
        if (job?.id === "soup-water" && robot.goal_pos_m[0] !== steps.at(-1)) {
          // Check the aisle stance before the first lateral command too.
          // A raised palm can reach its first target while a foot swings.
          const previous = steps.at(-1);
          if (previous !== undefined && steps.length <= 3) {
            const visual = cadFleet.visuals.get(id);
            if (!visual) throw new Error("Missing G1 pose at the valve");
            const from = visual.container.getWorldPosition(new Vector3());
            expect(packet.robots[0]?.joints.world_settled, start).toBe(true);
            expect(Math.hypot(from.x - previous, -from.z - 7.583), start).toBeLessThanOrEqual(.009);
          }
          expect(Boolean(robot.task?.retry), start).toBe(steps.length === 1 || steps.length === 2);
        }
        if (guarded && !installed && job?.id === "soup-water") {
          const button = props.soupAdditions.plan(batch, job, "g1")?.target;
          if (!button) throw new Error("The guard needs the fitted valve face");
          contacts.world.addFixture("closed-lever-guard", [{
            node: "guard",
            shape: {kind: "box", c: [button.x - .085, -button.z, button.y], half: [.012, .10, .10]},
          }]);
          installed = true;
        }
        const [x, y] = robot.pose.t;
        packet = controller.step(dt, idle);
        if (firstDockDistance === undefined && controller["worldDocking"].has(id)) {
          firstDockDistance = Math.hypot(robot.goal_pos_m[0] - x, robot.goal_pos_m[1] - y);
        }
        cell.afterStep(packet);
        const reading = fleet.read(id);
        if (!reading) throw new Error("Missing G1 whole-body reading");
        const motion = contacts.last?.agents.get(id);
        const water = props.soupAdditions.snapshot().firstWater;
        if (motion?.contacts.some(c => c.b.fixture === "closed-lever-guard" && c.a.agent === id)) hits++;
        if (water.flowKgS > 0) {
          expect(arrived).toBe(true);
          expect(motion?.touches.some(c => c.a.agent === id && c.a.link === "right.hand" &&
            c.b.fixture === "vessel:soup-addition-water-valve" && c.compliant && c.gap_m < 0)).toBe(true);
          firstWet = Math.min(firstWet, tick);
          lastWet = tick;
          if (Math.abs(water.valveTravelM - .0015) <= .0002) metered++;
        }
        if (job?.id === "soup-water") {
          const goal = robot.goal_pos_m[0];
          if (goal !== steps.at(-1)) steps.push(goal);
          if (Math.hypot(robot.pose.t[0] - 14.051, robot.pose.t[1] - 7.583) <= .009) arrived = true;
        }
        expect(reading.fallen).toBe(false);
        expect(reading.controller.qpFailures).toBe(0);
        if (batch.completed.has("soup-water") && !cell["releasing"].has(id)) break;
        if (guarded && hits >= hz) break;
      }
      const water = props.soupAdditions.snapshot().firstWater;
      const drawTicks = water.peakFlowKgS > 0 ? lastWet - firstWet + 1 : 0;
      const detail = JSON.stringify({hz, start, steps, pose: robot.pose.t, hits, metered, firstWet, lastWet, drawTicks, water});
      expect(arrived, detail).toBe(true);
      if (start === "aisle") expect(firstDockDistance, detail).toBeLessThan(.15);
      expect(steps.length).toBeGreaterThan(2);
      for (let i = 1; i < steps.length; i++) expect(Math.abs(steps[i]! - steps[i - 1]!)).toBeLessThan(.15);
      expect(water.spilled.waterKg + water.airborne.waterKg + water.valveTravelM + water.flowKgS).toBe(0);
      if (guarded) {
        expect(hits).toBeGreaterThanOrEqual(hz);
        expect(water.peakValveTravelM + water.peakFlowKgS + water.received.waterKg).toBe(0);
        expect(batch.completed.has("soup-water")).toBe(false);
      } else {
        expect(water.peakValveTravelM).toBeGreaterThanOrEqual(.0015);
        expect(water.peakValveTravelM).toBeLessThan(.003);
        const meteredKgS = 2.2 * 3.785411784 / 60 * (.0015 / .015);
        expect(drawTicks).toBeGreaterThan(0);
        expect(drawTicks * dt).toBeLessThan(1.25 * minestroneIngredients.firstWaterKg / meteredKgS);
        expect(metered, detail).toBeGreaterThanOrEqual(.85 * drawTicks);
        expect(water.complete).toBe(true);
        expect(water.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 10);
        expect(batch.history).toContainEqual(expect.objectContaining({id: "soup-water", worker: id}));
        expect(cell["releasing"].has(id), detail).toBe(false);
        expect(robot.pose.t[0]).toBeLessThan(13.751);
        expect(contacts.world.gapsBetween({agent: id}, {fixture: "vessel:soup-addition-water-valve"}, .055)).toHaveLength(0);
      }
    } finally {
      controller.useWorldPhysics(null);
      cell.dispose();
    }
  }
}, 250000);

test("G1 soup-water withdrawal clears captured P50 upper_arm_L contact so P95 chef-line seats vegetables at 30 Hz and 32 Hz", async () => {
  const name = "G1 soup-water withdrawal clears captured P50 upper_arm_L contact so P95 chef-line seats vegetables at 30 Hz and 32 Hz";
  if (process.env.FROB_G1_RANGE_CLEAR_TEST !== "1") {
    await runBun(process.execPath, ["test", "-t", name, import.meta.path], {
      env: { ...process.env, FROB_G1_RANGE_CLEAR_TEST: "1" }, timeout: 240000,
    });
    return;
  }
  const range = await fittedSoupRange();
  const prepPose = { x: 14.026553359838834, y: 8.454727438123458, yaw: 3.050195849331142 };
  const lineStart = { x: 1.52, y: 13.048, yaw: Math.PI / 2 };
  for (const hz of [30, 32] as const) {
    const dt = 1 / hz;
    const {controller, cadFleet, cell, contacts, batch} = await range();
    const internal = cell as unknown as {
      crew: import("./kitchen/kitchen_staff").KitchenStaffCrew;
      waiting: Map<string, [number, number]>;
      commandSeq: number;
    };
    const g1 = controller.robots.find((r) => r.id === "g1-01")!;
    g1.pose.t = [13.751, 7.583, 0];
    g1.yaw_rad = 0;
    g1.pose.q = [0, 0, 0, 1];
    internal.crew.release("chef-line");
    internal.crew.dispatch({
      staff_id: "chef-line", preset: "p95", seq: ++internal.commandSeq,
      at: lineStart, goal: lineStart, activity: "walk",
    });
    internal.waiting.set("chef-line", [lineStart.x, lineStart.y]);

    const neutral = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
    let packet = controller.snapshot();
    let contactWitness: { g1Link?: string; prepLink?: string; gapM: number; g1At: [number, number] } | null = null;
    let negativeBlocked = false;
    let loadVegWorker: string | null = null;

    for (let tick = 0; tick < Math.ceil(135 * hz); tick++) {
      if (!batch.completed.has("soup-water")) {
        internal.crew.release("chef-prep");
        internal.crew.dispatch({
          staff_id: "chef-prep", preset: "p50", seq: ++internal.commandSeq,
          at: prepPose, goal: prepPose, activity: "walk",
        });
        internal.waiting.set("chef-prep", [prepPose.x, prepPose.y]);
      }
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, neutral);
      cell.afterStep(packet);

      const lv = [...batch.assignments.values()].find((a) => a.id === "load-veg");
      if (lv && !loadVegWorker) loadVegWorker = lv.worker;
      const g1Res = contacts.last?.agents.get("g1-01");
      const g1Hit = g1Res?.contacts.find((c) => c.a.agent === "chef-prep" || c.b.agent === "chef-prep");
      if (g1Hit && !contactWitness) {
        const g1End = g1Hit.a.agent === "g1-01" ? g1Hit.a : g1Hit.b;
        const prepEnd = g1Hit.a.agent === "chef-prep" ? g1Hit.a : g1Hit.b;
        const g1Now = packet.robots.find((r) => r.id === "g1-01")!.pose_blender_m;
        contactWitness = { g1Link: g1End.link, prepLink: prepEnd.link, gapM: g1Hit.gap_m, g1At: [g1Now.x, g1Now.y] };

        // Same-pose negative control (non-mutating): relaxing G1's arm toward gait in place
        // without stepping back stays obstructed by chef-prep/upper_arm_L with solid collisions.
        const g1Commit = contacts.world.committedPose("g1-01")!;
        const prepCommit = contacts.world.committedPose("chef-prep")!;
        const handFrom = g1Commit.links["right.hand"]!;
        const armPose = prepCommit.links["upper_arm_L"]!;
        const handSolids = contacts.world.agentSolids("g1-01").filter((s) => s.link === "right.hand").map((s) => s.solid);
        const armSolids = contacts.world.agentSolids("chef-prep").filter((s) => s.link === "upper_arm_L").map((s) => s.solid);
        const saved = cadFleet.saveWorkGrip("g1-01");
        cadFleet.sync(packet.robots, packet.focal_robot, null, false);
        cadFleet.group.updateMatrixWorld(true);
        const handNode = cadFleet.visuals.get("g1-01")!.posed.find((p) => p.link.name === "right.hand")!.node;
        const negWorld = new SpatialContactWorld({ skin_m: contacts.world.skin, slideIterations: 0 });
        negWorld.registerAgent({ id: "g1-01", kind: "robot", links: [{ id: "right.hand", shapes: handSolids }] });
        negWorld.registerAgent({ id: "chef-prep", kind: "human", links: [{ id: "upper_arm_L", shapes: armSolids }] });
        negWorld.setAgentPose("g1-01", g1Commit.root, { "right.hand": handFrom });
        negWorld.setAgentPose("chef-prep", prepCommit.root, { upper_arm_L: armPose });
        let curHand = handFrom;
        let sawZero = false;
        let sawPair = false;
        for (let step = 0; step < 6; step++) {
          cadFleet.setWorkTarget("g1-01", null, 0.024, dt, undefined, { returnToGait: true });
          cadFleet.group.updateMatrixWorld(true);
          const handTo = poseFromThreeMatrix(handNode.matrixWorld);
          const neg = negWorld.resolve([
            { id: "g1-01", root: { from: g1Commit.root, to: g1Commit.root }, links: { "right.hand": { from: curHand, to: handTo } } },
            { id: "chef-prep", root: { from: prepCommit.root, to: prepCommit.root }, links: { upper_arm_L: { from: armPose, to: armPose } } },
          ]);
          const negRes = neg.agents.get("g1-01")!;
          curHand = negRes.links["right.hand"]!;
          const pairHit = neg.contacts.some((c) =>
            (c.a.agent === "g1-01" && c.a.link === "right.hand" && c.b.agent === "chef-prep" && c.b.link === "upper_arm_L") ||
            (c.b.agent === "g1-01" && c.b.link === "right.hand" && c.a.agent === "chef-prep" && c.a.link === "upper_arm_L"),
          );
          if (pairHit) sawPair = true;
          if (pairHit && negRes.fraction < 0.01) { sawZero = true; break; }
        }
        if (saved) cadFleet.restoreWorkGrip("g1-01", saved, 0, saved);
        cadFleet.sync(packet.robots, packet.focal_robot, null, false);
        cadFleet.group.updateMatrixWorld(true);
        negativeBlocked = sawPair && sawZero;
      }
      if (batch.completed.has("load-veg")) break;
    }

    const g1EndPose = packet.robots.find((r) => r.id === "g1-01")!.pose_blender_m;
    expect(batch.completed.has("soup-water")).toBe(true);
    expect(batch.firstWater.receivedKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 6);
    expect(batch.soup.waterKg + batch.soup.evaporatedKg).toBeGreaterThanOrEqual(minestroneIngredients.firstWaterKg - 1e-6);
    expect(contactWitness).not.toBeNull();
    expect(contactWitness!.g1Link).toBe("right.hand");
    expect(contactWitness!.prepLink).toBe("upper_arm_L");
    expect(contactWitness!.gapM).toBeLessThan(0.002);
    expect(negativeBlocked).toBe(true);
    expect(Math.hypot(g1EndPose.x - contactWitness!.g1At[0], g1EndPose.y - contactWitness!.g1At[1])).toBeGreaterThan(0.75);
    expect(contacts.world.gapsBetween({ agent: "g1-01" }, { agent: "chef-prep" }, 0.30)).toHaveLength(0);
    expect(loadVegWorker).toBe("chef-line");
    expect(batch.completed.has("load-veg")).toBe(true);
    expect(batch.vegetablesInSoupKg).toBeCloseTo(batch.vegetableLoadKg, 6);
    expect(batch.spilledVegetablesKg).toBe(0);
    expect(batch.humanWorkS).toBeGreaterThan(0);
    expect(batch.robotWorkS).toBeGreaterThan(0);
  }
}, 240000);
