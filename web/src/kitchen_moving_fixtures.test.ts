import { expect, test } from "bun:test";
import { Box3, type Group, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { eyeWorldSample, patrolWorldClearance } from "./kitchen/eye_safety";
import { committedBody, type PosedSolid } from "./kitchen/posed_clearance";
import { readBumper, type KitchenWorldHandle } from "./kitchen/frankensim_world";
import { CommissaryFleetController, manifestFromKitchenFiles, type FleetPacket } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { type FixtureMotion, includeMovingFixtures, movingBoxRows, movingClearance, physicalFixtures } from "./kitchen/moving_fixtures";
import { floorRectGap } from "./kitchen/patrol_footprint";
import { patrolWorld } from "./kitchen/patrol_world_family";
import { type SafetySample } from "./kitchen/safety_labels";
import { worldElapsed } from "./kitchen/world_clock";
import { WorldFleet } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";

const file = (suffix: string) => Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200." + suffix, import.meta.url));
const manifest = await file("scene3d.v1.json").json();
const map = manifestFromKitchenFiles(await file("site_metadata.json").json(), manifest);
const { createKitchenMovers }: { createKitchenMovers: (model: Group, manifest: unknown) => MovingFixtures } =
  await import(new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href);
const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
const hardware = await Bun.file(new URL("../static/kitchen/fixtures/equipment_contacts.glb", import.meta.url)).arrayBuffer();
const pkg = new URL("../static/kitchen/world/", import.meta.url);
const bindings = await import(new URL("frob_kitchen_world.js", pkg).href);
bindings.initSync({module: new WebAssembly.Module(await Bun.file(new URL("frob_kitchen_world_bg.wasm", pkg)).arrayBuffer())});

const groups = ["hazard-speedrack-aisle", "hazard-walkin-door", "hazard-combi-door"];
function probe(x: number, y: number, vx = 0): SafetySample {
  return { t: 0, x, y, vx, vy: 0, yaw: 0, wz: 0, clearance_m: Infinity, nearest: null,
    ttc_s: null, ttc_with: null, ttc_speed_mps: null, contact_n: 0, contact_peak_n: 0,
    contact_with: null, contact_link: null, contact_impulse_ns: 0, substep_s: .004 };
}

// Fitted GLB face measurements in the moving frame, independent of the box packer.
// A 10 mm radius probe just touches the rack post, bottom combi rail or walk-in panel.
// Advance by a fraction of the measured tick at its accepted velocity.
function touch(m: FixtureMotion, dt: number, fraction: number) {
  const rack = m.id === "hazard-speedrack-aisle";
  const [x, y, z] = rack ? [-.2357 - .01, -.32855, 1] as const :
    m.id === "hazard-combi-door" ? [.395625, -.042 - .01, -.812] as const : [.37, -.045 - .01, .3] as const;
  const at = (i: number) => m.from[i]! + fraction * (m.to[i]! - m.from[i]!);
  const c = Math.cos(at(3)), s = Math.sin(at(3));
  const omega = (m.from[3] - m.to[3]) / dt;
  const normalSpeed = rack ? (m.from[0] - m.to[0]) / dt : x * omega;
  const surfaceSpeed = Math.hypot(normalSpeed, (y + .01) * omega);
  return { x: at(0) + c*x - s*y, y: at(1) + s*x + c*y, z: at(2) + z, surfaceSpeed, normalSpeed };
}

// Match the native moving-fixture experiment with the fitted kitchen's entire assembly. A free 2 kg
// sphere, no gravity or friction, acquires the face's normal speed. A future swept box would hit early.
function checkImpact(m: FixtureMotion, dt: number) {
  const sphere = `<robot name="probe"><link name="ball">
    <inertial><mass value="2"/><inertia ixx=".00008" iyy=".00008" izz=".00008" ixy="0" ixz="0" iyz="0"/></inertial>
    <collision><geometry><sphere radius=".01"/></geometry></collision>
  </link></robot>`;
  const h = .001;
  for (const phase of [1.61, .61]) {
    const p = touch(m, dt, phase);
    const w: KitchenWorldHandle = new bindings.KitchenWorld(h, 0, 0, 0);
    try {
      w.add_robot_urdf("probe", sphere, "", new Uint32Array(), new Float64Array(), p.x, p.y, p.z, 1, 0, 0, 0, 0);
      if (!w.set_moving_boxes) throw Error("Installed world lacks KitchenWorld.set_moving_boxes");
      w.set_moving_boxes(movingBoxRows([m]), dt, 0);
      let first = Infinity, impulse = 0;
      for (let j = 0; j < Math.round(dt/h); ++j) {
        w.step(h);
        const b = readBumper(w, "probe");
        if (b.peakN > 1e-4) first = Math.min(first, j*h);
        impulse += b.impulseNs;
      }
      expect(w.time()).toBeCloseTo(dt, 10);
      if (phase > 1) {
        expect(impulse).toBe(0);
        w.step(2*dt);
        expect(readBumper(w, "probe").impulseNs).toBe(0);
      } else {
        expect(Math.abs(first - phase*dt)).toBeLessThanOrEqual(h + 1e-9);
        expect(Math.abs(impulse / (2*p.normalSpeed) - 1)).toBeLessThan(.03);
        expect(Math.abs(Math.hypot(...w.body_v("probe").slice(0,3)) / p.normalSpeed - 1)).toBeLessThan(.03);
      }
      expect(w.narrowphase_error_count()).toBe(0);
    } finally { w.free(); }
  }
}

// Decode the actual native rows in Three's axes. Compare to every drawn vertex independently
// of the CAD resolver's local bounds, including the hinge lift and the undercarriage.
function nativeBounds(m: FixtureMotion) {
  const rows = movingBoxRows([m]), box = new Box3();
  expect(rows.length).toBeGreaterThan(0);
  expect(rows[0]).toBe(groups.indexOf(m.id));
  expect(Array.from(rows.slice(7, 11))).toEqual(m.from);
  for (let i = 0; i < rows.length; i += 15) {
    const hx = rows[i+1]!, hy = rows[i+2]!, hz = rows[i+3]!;
    const x = rows[i+4]!, y = rows[i+5]!, z = rows[i+6]!;
    const c = Math.cos(rows[i+14]!), s = Math.sin(rows[i+14]!);
    const center = new Vector3(rows[i+11]! + c*x - s*y, rows[i+13]! + z, -rows[i+12]! - s*x - c*y);
    const extent = new Vector3(Math.abs(c)*hx + Math.abs(s)*hy, hz, Math.abs(s)*hx + Math.abs(c)*hy);
    box.expandByPoint(center.clone().sub(extent)).expandByPoint(center.add(extent));
  }
  return box;
}

for (const fitted of [false,true]) for (const hz of [30, 32]) for (const blocked of [false, true]) {
  test(`seed 3 at ${hz} Hz, ${blocked ? "obstructed" : "free"} rack and hinges match the ${fitted ? "fitted" : "base"} GLB throughout both sweeps`, async () => {
    const room = (await new GLTFLoader().parseAsync(await file("glb").arrayBuffer(), "")).scene;
    if (fitted) installEquipmentContacts(room, manifest, (await new GLTFLoader().parseAsync(hardware, "")).scene);
    const movers = createKitchenMovers(room, manifest);
    const scene = new Scene();
    scene.add(room, movers.rack);
    scene.updateMatrixWorld(true);
    const nodes = [movers.rack, ...["walkin_door", "combi_door"].map(key => movers.doors.find(h => h.hazard === key)!.door)];
    const contacts = new ServiceContacts(room, movers), cad = new KitchenCadFleet();
    const fleet = new CommissaryFleetController(map, "patrol", undefined, true, "fixed-map", patrolWorld(3));
    const stops: [number,number,number][] = [[7.30,7.01,1], [5.37,2.68,1.10], [14.12,10.28,.93]];
    if (blocked) stops.forEach((c, i) => contacts.world.addFixture(groups[i]!, [
      { shape: { kind: "box", c, half: [.02,.02,.02] } },
    ]));
    let packet = fleet.snapshot();
    // Isolate the three fixture sweeps from passing robots, using the real scene contact solver.
    packet.robots = [];
    const step = () => {
      const next: FleetPacket = { ...packet, sim_time_s: packet.sim_time_s + 1/hz };
      contacts.patrol(cad, packet, next);
      packet = next;
      return next.moving_fixtures!;
    };
    const toggle = (on: boolean) => {
      for (const key of ["walkin_door", "speedrack_aisle", "combi_door"] as const) fleet.toggleHazard(key, on);
      packet.hazards = fleet.snapshot().hazards;
    };
    packet.sim_time_s = 15/hz;
    expect(step()).toEqual([]);
    toggle(true);
    const planner = fleet.activeObstacles();
    expect(planner.filter(b => groups.includes(b.id))).toHaveLength(3);
    expect(physicalFixtures(planner, false)).toBe(planner);
    let worst = 0;
    const probed = new Set<string>();
    const clipped = new Set<string>(), previous = new Map<string, FixtureMotion>();
    for (let i = 1; i <= 2*hz + 2; i++) {
      if (i === hz + 1) {
        toggle(false);
        if (blocked) groups.forEach(id => contacts.world.removeFixture(id));
      }
      const motion = step();
      if (i <= hz + 1) expect(motion).toHaveLength(3);
      expect(physicalFixtures(planner, true).some(b => groups.includes(b.id))).toBe(false);
      for (const m of motion) {
        const node = nodes[groups.indexOf(m.id)]!, last = previous.get(m.id);
        if (last) {
          expect(m.from.slice(0,3)).toEqual(last.to.slice(0,3));
          expect(Math.cos(m.from[3] - last.to[3])).toBeCloseTo(1, 12);
        }
        expect(Math.abs(m.to[3] - m.from[3])).toBeLessThan(.4);
        previous.set(m.id, m);
        const fraction = contacts.last!.agents.get(node.name)!.fraction;
        if (fitted && !probed.has(m.id) && (blocked ? fraction > 0 && fraction < 1 : i === 2)) {
          // Project a stationary probe 0.61 ticks beyond this accepted pose. A clipped
          // stroke ends here, so even a near miss must have no future intersection.
          const dt = worldElapsed((15+i)/hz, (16+i)/hz);
          checkImpact(m, dt);
          const p = touch(m, dt, 1.61);
          const sample = includeMovingFixtures(probe(p.x, p.y), .01, p.z + .01, [m], dt);
          expect(sample.clearance_m).toBeGreaterThan(0);
          if (blocked) expect(sample.ttc_s).toBeNull();
          else {
            expect(sample.ttc_s).toBeCloseTo(.61 * dt, 7);
            expect(sample.ttc_with).toBe(m.id);
            expect(sample.ttc_speed_mps).toBeCloseTo(p.surfaceSpeed, 5);
          }
          probed.add(m.id);
        }
        if (fraction < 1) {
          if (fraction > 0) clipped.add(m.id);
          expect(m.remaining).toBe(0);
        }
        if (fitted && i % 4 === 0) {
          // Independent forward transform into the room. Check both camera footprints on
          // each side of contact, including the stationary ticks of an obstructed stroke.
          const p = touch(m, 1/hz, 1), height = p.z + .01;
          const c = Math.cos(m.to[3]), s = Math.sin(m.to[3]);
          const rect = {x: p.x, y: p.y, c: .6, s: .8, length: .04, width: .02};
          let expected = Infinity;
          for (const [x,y,z,hx,hy,hz] of m.parts) {
            if (m.to[2] + z - hz >= height || m.to[2] + z + hz <= .002) continue;
            expected = Math.min(expected, floorRectGap(rect, {x: m.to[0] + c*x - s*y,
              y: m.to[1] + s*x + c*y, c, s, length: hx, width: hy}).gap);
          }
          expect(movingClearance(rect, height, [m], 10)).toBeCloseTo(expected, 9);
          expect(movingClearance({x: p.x, y: p.y, r: .005}, height, [m], 10)).toBeCloseTo(.005, 6);
          expect(movingClearance({x: p.x, y: p.y, r: .015}, height, [m], 10)).toBeCloseTo(-.005, 6);
        }
        const packed = nativeBounds(m), drawn = new Box3().setFromObject(node, true);
        worst = Math.max(worst, packed.min.distanceTo(drawn.min), packed.max.distanceTo(drawn.max));
        expect(worst).toBeLessThan(.001);
        if (i === 4 && m.id === groups[0]) {
          // Fitting the handles and casters changes the runout next to the insulated carriers.
          if (hz === 32) expect(m.to[0]).toBeCloseTo(fitted ? 7.654218 : 7.668326, 6);
          const distinct = new Set(m.parts.map(part => part.map(v => Math.round(v * 1e8)).join(",")));
          expect(distinct.size).toBe(m.parts.length);
          // The front caster is a 127 mm diameter wheel, centred 63.5 mm above the ground.
          // Close to the tile its rim is well behind the leading edge at the axle height.
          const reaches = (x: number, z: number) => m.parts.some(([cx,cy,cz,hx,hy,hz]) =>
            Math.abs(cx-x) <= hx && Math.abs(cy-.255) <= hy && Math.abs(cz-z) <= hz);
          if (!fitted) {
            expect(reaches(.254,.005)).toBe(false);
            expect(reaches(.254,.0635)).toBe(true);
            expect(reaches(.1955,.005)).toBe(true);
          }
          const dt = worldElapsed(19/hz, 20/hz);
          // This point is inside the planned destination but still west of the moving left post.
          const sample = includeMovingFixtures(probe(7.31, 7.01), .01, 1.2, [m], dt);
          expect(sample.clearance_m).toBeGreaterThan(.06);
          expect(sample.ttc_s).toBeGreaterThan(0);
          expect(sample.ttc_speed_mps).toBeCloseTo((m.from[0] - m.to[0])/dt, 8);
        }
      }
    }
    expect([...clipped].sort()).toEqual(blocked ? [...groups].sort() : []);
    if (fitted) expect([...probed].sort()).toEqual([...groups].sort());
    expect(movers.rack.visible).toBe(false);
    expect(packet.moving_fixtures!.some(m => m.id === groups[0])).toBe(false);
    expect(packet.moving_fixtures!.every(m => m.to[3] > m.from[3])).toBe(true);
    console.log({ hz, fitted, blocked, worst_mm: worst*1000, native_impacts: probed.size });
  }, 60000);
}

test("the native drive leaves the future aisle clear until the real rolling rack reaches the robot", async () => {
  await initKitchenWasm();
  for (const hz of [30,32]) {
    const room = (await new GLTFLoader().parseAsync(await file("glb").arrayBuffer(), "")).scene;
    const movers = createKitchenMovers(room, manifest);
    const scene = new Scene();
    scene.add(room, movers.rack);
    const contacts = new ServiceContacts(room, movers), cad = new KitchenCadFleet();
    const fleet = new CommissaryFleetController(map, "patrol", undefined, true, "fixed-map", patrolWorld(3));
    expect(fleet.initializeNativeMechanics()).toBe(true);
    const id = fleet.addRobot("omni-3", "test-probe", { position:[7.1,7.33145,0], yaw:0 });
    for (const r of [...fleet.robots]) if (r.id !== id) fleet.removeRobot(r.id);
    fleet.setMotionAcceptance((a,b) => contacts.patrol(cad,a,b),
      { coldRoomDoors:false, articulatedRobots:true, movingFixtures:true });
    fleet.toggleHazard("speedrack_aisle", true);
    const step = () => fleet.step(1/hz, { collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0,
      source:"neutral", frame_seq:0, latency_ms:0 });
    const first = step(), robot = first.robots[0]!;
    expect(first.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    expect(first.obstacles_active.find(o => o.id === groups[0])!.min_m[0]).toBeLessThan(7.1);
    expect(first.moving_fixtures![0]!.to[0]).toBeGreaterThan(7.78);
    expect(fleet.patrolCameraClearance(id)).toBeGreaterThan(0);
    expect(robot.mechanics.contact.bumper_force_n).toBe(0);
    expect(Math.abs(robot.pose_blender_m.x - 7.1)).toBeLessThan(.002);
    expect(contacts.last!.agents.get(movers.rack.name)!.fraction).toBe(1);
    for (let i = 0; i < 15; i++) step();
    const held = fleet.snapshot().moving_fixtures![0]!;
    expect(contacts.last!.agents.get(movers.rack.name)!.fraction).toBe(0);
    expect(held.remaining).toBe(0);
    expect(held.to[0]).toBeLessThan(first.moving_fixtures![0]!.to[0]);
    expect(held.to[0]).toBeGreaterThan(7.5);
    const gap = fleet.patrolCameraClearance(id)!;
    fleet.toggleHazard("speedrack_aisle", false);
    const withdrawing = step();
    expect(withdrawing.moving_fixtures![0]!.to[0]).toBeGreaterThan(held.to[0]);
    expect(withdrawing.obstacles_active.some(b => b.id === groups[0])).toBe(false);
    expect(fleet.patrolCameraClearance(id)!).toBeGreaterThan(gap);
    expect(fleet.patrolCameraClearance(id)!).toBeLessThan(gap + .1);
  }
}, 30000);

test("the G1 camera and mechanical tick see the same fitted rack during insertion and withdrawal", async () => {
  await initKitchenWasm();
  const posedMs: number[] = [];
  for (const hz of [30,32]) {
    const room = (await new GLTFLoader().parseAsync(await file("glb").arrayBuffer(), "")).scene;
    installEquipmentContacts(room, manifest, (await new GLTFLoader().parseAsync(hardware, "")).scene);
    const movers = createKitchenMovers(room, manifest), scene = new Scene();
    scene.add(room, movers.rack);
    scene.updateMatrixWorld(true);
    const contacts = new ServiceContacts(room, movers), cad = new KitchenCadFleet();
    const fleet = new CommissaryFleetController(map, "patrol", undefined, true, "fixed-map", patrolWorld(3));
    const id = fleet.addRobot("g1", "probe", {position: [6.66,7.33145,0], yaw: 0});
    for (const r of [...fleet.robots]) if (r.id !== id) fleet.removeRobot(r.id);
    expect(fleet.initializeNativeMechanics()).toBe(true);
    fleet.setMotionAcceptance((a,b) => contacts.patrol(cad,a,b),
      {coldRoomDoors: false, articulatedRobots: true, movingFixtures: true});
    const world = new WorldFleet(bindings, worldRobotModels());
    fleet.useWorldPhysics(world);
    const step = () => fleet.step(1/hz, {collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0,
      source:"neutral", frame_seq:0, latency_ms:0});
    try {
      for (let i = 0; i < 16; ++i) step();
      const start = world.timeS, builds = world.builds;
      if (start === null) throw Error("G1 has no native clock after 16 ticks");
      for (let i = 0; i < 24; ++i) {
        if (i === 0 || i === 15) fleet.toggleHazard("speedrack_aisle", i === 0);
        const packet = step(), robot = packet.robots[0]!;
        const sample = eyeWorldSample(packet, world, id, fleet.map, [], new Map(), fleet.fixtureStepS)!;
        expect(sample.moving_box_support).toBe(true);
        expect(sample.body_model).toBe("catalog-disc");
        // The label's own body model: the posed links at the same station, beside the disc's values.
        const began = performance.now();
        let body: PosedSolid[] = [];
        const label = eyeWorldSample(packet, world, id, fleet.map, [], new Map(), fleet.fixtureStepS,
          at => body = committedBody(contacts.world, id, [], at))!;
        posedMs.push(performance.now() - began);
        expect(label.body_model).toBe("posed-solids");
        expect([label.disc_clearance_m, label.disc_ttc_s]).toEqual([sample.clearance_m, sample.ttc_s]);
        expect([label.t, label.x, label.y, label.yaw, label.contact_peak_n]).toEqual([sample.t, sample.x, sample.y, sample.yaw, sample.contact_peak_n]);
        expect(body.length).toBeGreaterThan(15);
        // The body stands where the world says it does: its base link is over the station.
        const base = body.find(s => s.link === "base")!.pose!;
        expect(Math.hypot(base.p[0] - sample.x, base.p[1] - sample.y)).toBeLessThan(.1);
        expect(body.some(s => s.link === label.clearance_link)).toBe(true);
        expect(label.nearest).toBe("hazard-speedrack-aisle");
        expect(Math.abs(label.clearance_m - sample.clearance_m)).toBeLessThan(.5);
        expect(world.builds).toBe(builds);
        expect(sample.t - start).toBeCloseTo(worldElapsed(16/hz, (17+i)/hz), 9);
        expect(sample.nearest).toBe("hazard-speedrack-aisle");
        const gap = patrolWorldClearance(packet, robot, fleet.map);
        expect(gap).toBeCloseTo(sample.clearance_m, 10);
        if (i === 0 || i === 15) {
          const boxes = {...packet, moving_fixtures: undefined};
          const planned = patrolWorldClearance(boxes, robot, fleet.map);
          expect(planned).toBeCloseTo(eyeWorldSample(boxes, world, id, fleet.map, [], new Map())!.clearance_m, 10);
          if (i === 0) expect(gap).toBeGreaterThan(planned + .35);
          else expect(gap).toBeLessThan(planned - .5);
        }
      }
    } finally { world.dispose(); }
  }
  posedMs.sort((a, b) => a - b);
  console.log("posed label sample ms", {median: posedMs[posedMs.length >> 1], max: posedMs.at(-1), samples: posedMs.length});
}, 45000);

test("camera clearance respects nearer steel, low chassis and an already overlapping panel", () => {
  const hinge: FixtureMotion = {id: "hazard-combi-door", from: [0,0,1,0], to: [0,0,1,Math.PI/2],
    parts: [[.5,0,0,.5,.05,.1]], remaining: 0};
  const body = {x: .2, y: .5, c: 1, s: 0, length: .1, width: .2};
  expect(movingClearance(body, .8, [hinge], .3)).toBe(.3);
  expect(movingClearance(body, 1, [hinge], .03)).toBe(.03);
  expect(movingClearance(body, 1, [hinge], .3)).toBeCloseTo(.05, 10);
  expect(movingClearance({...body, x: .1}, 1, [hinge], -.02)).toBeCloseTo(-.05, 10);
});

test("translation ends at the stop, then only the approaching robot can close the gap", () => {
  const rack: FixtureMotion = {id: "hazard-speedrack-aisle", from: [2.1,0,0,0], to: [2,0,0,0],
    parts: [[0,0,.5,.2,.3,.5]], remaining: 5};
  const read = (x: number, vx = 0) => includeMovingFixtures(probe(x,0,vx), .1, 1, [rack], .1);
  expect(read(0).ttc_s).toBeNull();
  expect(read(1.5).ttc_s).toBeCloseTo(.2, 10);
  expect(read(0,.5).ttc_s).toBeCloseTo(2.4, 10);
  expect(read(0,.5).ttc_speed_mps).toBeCloseTo(.5, 10);
  expect(read(1.5,-1).ttc_s).toBeNull();
  expect(includeMovingFixtures(probe(1.5,0), .1, 1, [{...rack, remaining:0}], .1).ttc_s).toBeNull();
});

test("a nearer obstacle does not mask a fixture crossing mid-stroke or after the stop", () => {
  const rack: FixtureMotion = {id:"hazard-speedrack-aisle", from:[-2.1,0,0,0], to:[-2,0,0,0],
    parts:[[0,0,.5,.2,.3,.5]], remaining:40};
  const read = (x: number, vx: number, m = rack) => includeMovingFixtures({
    ...probe(x,0,vx), clearance_m:.05, nearest:"counter", ttc_s:6, ttc_with:"peer",
  }, .1, 1, [m], .1);
  // Neither endpoint overlaps. The rack crosses the stationary probe in between.
  const crossing = read(0,0);
  expect(crossing.nearest).toBe("counter");
  expect(crossing.ttc_s).toBeCloseTo(1.7, 10);
  expect(crossing.ttc_with).toBe(rack.id);
  // The rack and probe are equally fast until the rack parks. Then the probe catches up.
  expect(read(-3,1).ttc_s).toBeCloseTo(4.7, 10);
  expect(read(-3,0).ttc_with).toBe("peer");
  const hinge: FixtureMotion = {id:"hazard-combi-door", from:[0,0,0,-.1], to:[0,0,0,0],
    parts:[[.8,0,.5,.2,.02,.5]], remaining:32};
  const tip = includeMovingFixtures({...probe(0,1.09), clearance_m:.05}, .1, 1, [hinge], .1);
  expect(tip.ttc_with).toBe(hinge.id);
  expect(tip.ttc_s).toBeLessThan(Math.PI/2);
});

test("a swinging leaf reaches the rim at the analytic angle, with signed rotation and local surface speed", () => {
  for (const sign of [-1,1]) {
    const hinge: FixtureMotion = {id:"hazard-walkin-door", from:[0,0,0,-sign*.1], to:[0,0,0,0],
      parts:[[.5,0,.5,.5,.02,.5]], remaining:10};
    const read = (theta: number) => includeMovingFixtures(probe(.8*Math.cos(theta),.8*Math.sin(theta)),.03,1,[hinge],.1);
    const hit = read(sign*.65);
    expect(hit.ttc_s).toBeCloseTo(.65-Math.asin(.05/.8), 6);
    expect(hit.ttc_speed_mps).toBeCloseTo(Math.sqrt(.8**2-.05**2+.02**2), 6);
    expect(read(-sign*.65).ttc_s).toBeNull();
    expect(read(0).ttc_s).toBe(0);
    expect(read(0).ttc_speed_mps).toBeCloseTo(.8, 8);
    expect(read(1.4*sign).ttc_s).toBeNull();
  }
});

test("grazing outside a rotating arc and extreme angular speed terminate promptly without hanging", () => {
  // Normal swinging door with a stationary probe 2e-7 m outside the swept outer radius:
  // without radial pruning / step cap, gap / bound would spin for ~16M iterations.
  const door: FixtureMotion = {
    id: "hazard-walkin-door",
    from: [0, 0, 0, -0.1],
    to: [0, 0, 0, 0],
    parts: [[0.5, 0, 0.5, 0.05, 0.02, 0.5]],
    remaining: 64,
  };
  const outerR = Math.hypot(0.55, 0.02);
  const t0 = performance.now();
  const graze = includeMovingFixtures(probe(0, outerR + 0.01 + 2e-7), 0.01, 1, [door], 0.1);
  expect(graze.ttc_s).toBeNull();
  expect(graze.nearest).toBe(door.id);
  expect(performance.now() - t0).toBeLessThan(100);

  // Huge omega = 1e12 rad/s from tiny dt = 1e-13 s makes g / bound <= float64 ulp / cap.
  const fastDoor: FixtureMotion = {
    id: "hazard-walkin-door",
    from: [0, 0, 0, 0],
    to: [0, 0, 0, 0.1],
    parts: [[0.5, 0, 0.5, 0.05, 0.02, 0.5]],
    remaining: 1e13,
  };
  const t1 = performance.now();
  const fast = includeMovingFixtures(probe(0.49, 0.08), 0.01, 1, [fastDoor], 1e-13);
  expect(fast.nearest).toBe(fastDoor.id);
  expect(fast.clearance_m).toBeLessThan(0.1);
  expect(fast.ttc_s).not.toBeNull();
  expect(performance.now() - t1).toBeLessThan(200);

  // Non-intersecting fast spin inside pivotRadius must also terminate promptly via step cap.
  const t2 = performance.now();
  const innerMiss = includeMovingFixtures(probe(0.1, 0), 0.01, 1, [fastDoor], 1e-13);
  expect(innerMiss.ttc_s).toBeNull();
  expect(performance.now() - t2).toBeLessThan(200);
});
