import { expect, test } from "bun:test";
import { Box3, Group, Matrix4, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenStaffCrew, parseStaffManifest, type Vec3 } from "./kitchen/kitchen_staff";
import { HotPanCarry } from "./kitchen/meal_hot_carry";
import { GraspContacts } from "./kitchen/meal_grasp_contacts";
import { visibleSolids } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { mealStations } from "./kitchen/meal_service";
import { kitchenLocalPoseFromThreeMatrix, solidGap, SpatialContactWorld, vesselAgentDef } from "./kitchen/spatial_contacts";
import { ServingPan } from "./kitchen/serving_pan";

const bytes = await Bun.file(new URL("../static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb", import.meta.url))
  .arrayBuffer();
const source = (await new GLTFLoader().parseAsync(bytes, "")).scene;
const kitchen = (v: Vector3): [number, number, number] => [v.x, -v.z, v.y];
function fixture() {
  const shell = source.clone(true), box = new Box3().setFromObject(shell);
  shell.position.copy(box.getCenter(new Vector3()).negate());
  shell.position.y = -box.min.y;
  const pan = new Group();
  pan.add(shell);
  const carry = new HotPanCarry(pan);
  pan.position.set(14.72, 0.8344, -7.45);
  const g = carry.grips();
  return { pan, carry, g, sockets: { grip_L: kitchen(g.left), pinch_grip_R: kitchen(g.right) } };
}

test("two original GN rim grips carry the hot pan through a translation and quarter turn", () => {
  const { pan, carry, g, sockets } = fixture();
  expect(g.right.distanceTo(g.left)).toBeCloseTo(0.309, 8);
  expect(g.left.y - pan.position.y).toBeCloseTo(0.098, 8);
  expect(carry.atGrip({ sockets })).toBe(true);
  const rotation = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), Math.PI / 2);
  const destination = new Vector3(10.7, 1.18, -9.03);
  const move = (at: Vector3) => at.clone().sub(pan.position).applyQuaternion(rotation).add(destination);
  const placement = carry.motion({
    sockets_from: sockets,
    sockets_to: { grip_L: kitchen(move(g.left)), pinch_grip_R: kitchen(move(g.right)) },
  });
  const [x, y, z] = placement.to.p, [qx, qy, qz, qw] = placement.to.q;
  const q = new Quaternion(qx, qz, -qy, qw);
  expect(new Vector3(x, z, -y).distanceTo(destination)).toBeLessThan(1e-8);
  expect(q.angleTo(rotation)).toBeLessThan(1e-7);
  const rigid = new Matrix4().compose(destination, q, new Vector3(1, 1, 1));
  for (const rim of [g.left, g.right]) {
    expect(pan.worldToLocal(rim.clone()).applyMatrix4(rigid).distanceTo(move(rim))).toBeLessThan(1e-8);
  }
});

test("the soup hotel stays on its support when a hand misses or tries to stretch the steel", () => {
  const { carry, g, sockets } = fixture();
  const miss = { ...sockets, grip_L: kitchen(g.left.clone().add(new Vector3(0, 0.045, 0))) };
  const proposed = {
    grip_L: kitchen(g.left.clone().add(new Vector3(0, 0.07, 0))),
    pinch_grip_R: kitchen(g.right.clone().add(new Vector3(0, 0.07, 0))),
  };
  expect(carry.atGrip({ sockets: miss })).toBe(false);
  const refused = carry.motion({ sockets_from: miss, sockets_to: proposed });
  expect(refused.to).toEqual(refused.from);
  const stretched = carry.motion({
    sockets_from: sockets,
    sockets_to: { ...sockets, pinch_grip_R: kitchen(g.right.clone().add(new Vector3(0.05, 0, 0))) },
  });
  expect(stretched.to).toEqual(stretched.from);
});

for (const hz of [30, 32] as const) {
  test(`the P05 cook clears the griddle pan and filler post during pickup and withdrawal at ${hz} Hz`, async () => {
    const dt = 1 / hz;
    const data = (path: string) => Bun.file(new URL("../static/kitchen/" + path, import.meta.url));
    const scene = await data("assets/commissary_catering_3200.scene3d.v1.json").json();
    const props = await MealProps.load(mealStations(scene.fixtures), async name =>
      (await new GLTFLoader().parseAsync(await data("meal/" + name + ".glb").arrayBuffer(), "")).scene);
    const rig = parseStaffManifest(await data("staff/staff_rig_manifest.json").json());
    const crew = new KitchenStaffCrew(rig), id = "chef-prep";
    // The last step in the cold shift stops 24.6 mm short of the dock.
    const at = { x: 14.09639, y: 7.18006, yaw: 0 };
    const pan = props.cargo.get("soup-pan")!;
    const valve = props.soupAdditions.physical().find(p => p.id === "soup-addition-water-valve");
    if (!valve) throw new Error("Missing range valve");
    valve.mesh.updateWorldMatrix(true, true);
    pan.updateWorldMatrix(true, true);
    const filler = visibleSolids(valve.mesh), fixed = kitchenLocalPoseFromThreeMatrix(valve.mesh.matrixWorld);
    const steel = visibleSolids(pan), pose = kitchenLocalPoseFromThreeMatrix(pan.matrixWorld);
    expect(filler.length).toBeGreaterThan(0);
    expect(steel.length).toBeGreaterThan(0);
    const carry = props.hotPan, { left, right } = carry.grips();
    const start = { grip_L: kitchen(left), pinch_grip_R: kitchen(right) };
    const reach = (seq: number, lift: number, back = 0) => {
      const target = (p: Vector3) => ({ x: p.x - back, y: -p.z, z: p.y + lift });
      crew.dispatch({ staff_id: id, preset: "p05", seq, goal: at, activity: "prep", gesture: "touch",
        carry_hand: "both", left_work_point: target(left), work_point: target(right) });
    };
    const hover = right.y + 0.14;
    crew.dispatch({ staff_id: id, preset: "p05", seq: 1, goal: at, activity: "prep", gesture: "touch",
      carry_hand: "both", left_work_point: { x: 14.321, y: -left.z, z: hover },
      work_point: { x: 14.321, y: at.y, z: hover } });
    for (let i = 0; i < hz; i++) crew.step(dt);
    reach(2, 0.14);
    const near = (v: Vec3, p: Vector3) => Math.hypot(v[0] - p.x, v[1] + p.z, v[2] - hover) < 0.065;
    // Match the workcell's transition as soon as both hands reach the hover tolerance.
    let hovering = false;
    for (let i = 0; i < hz && !hovering; i++) {
      const frame = crew.step(dt)[0]!;
      expect(frame.audit.rom_violations).toEqual([]);
      hovering = near(frame.sockets.grip_L, left) && near(frame.sockets.pinch_grip_R, right);
    }
    expect(hovering).toBe(true);
    const before = crew.frames()[0]!;
    expect(carry.atGrip(before)).toBe(false);
    reach(3, 0);
    // A refused step must leave the wrist and both elbow bearings unchanged.
    crew.propose(dt);
    crew.commitFraction(id, 0);
    const after = crew.frames()[0]!;
    expect(after.volumes).toEqual(before.volumes);
    expect(after.sockets).toEqual(before.sockets);
    // Stop at the workcell's grip and withdrawal thresholds. Measure the
    // moving steel from both actual sockets, including the first lift.
    for (const [seq, lift, back] of [[3, 0, 0], [4, 0.072, 0], [5, 0.072, 0.16], [6, 0.137, 0.16]] as const) {
      if (seq > 3) reach(seq, lift, back);
      let reached = false;
      for (let i = 0; i < hz && !reached; i++) {
        const frame = crew.step(dt)[0]!;
        expect(frame.audit.rom_violations).toEqual([]);
        expect(frame.audit.com_inside_support).toBe(true);
        const { grip_L: l, pinch_grip_R: r } = frame.sockets;
        const current = seq === 3 ? pose : carry.motion({ sockets_from: start, sockets_to: frame.sockets }).to;
        if (seq > 3) {
          expect(Math.hypot(l[0] - r[0], l[1] - r[1], l[2] - r[2])).toBeCloseTo(left.distanceTo(right), 5);
          expect(l[2]).toBeCloseTo(r[2], 5);
        }
        for (const link of ["forearm_L", "forearm_R", "upper_arm_L", "upper_arm_R"]) {
          const arm = frame.volumes.find(v => v.capsule_id === link)!;
          const capsule = { kind: "capsule" as const, a: arm.p0, b: arm.p1, r: arm.radius_m };
          const gap = Math.min(...steel.map(s => solidGap(capsule, null, s, current).gap),
            ...filler.map(s => solidGap(capsule, null, s, fixed).gap));
          expect(gap, `${link} at stage ${seq} step ${i}`).toBeGreaterThan(0.0005);
        }
        reached = seq === 3 ? carry.atGrip(frame)
          : Math.hypot(r[0] - right.x + back, r[1] + right.z, r[2] - right.y - lift) < 0.025;
      }
      expect(reached, "reach stage " + seq).toBe(true);
    }
  });
}

test("the catalog hotel retains its measured upright capacity and the low corner drains by gravity", () => {
  const {pan}=fixture(), liquid=new ServingPan(pan), axis=new Vector3(1,0,-1).normalize();
  const lean=(angle:number)=>new Quaternion().setFromAxisAngle(axis,angle);
  const capacity=liquid.retainedAt(lean(0));
  expect(capacity).toBeCloseTo(liquid.mouth.capacityKg,9);
  expect(capacity).toBeGreaterThan(5);
  expect(liquid.discharge(0.70,1/30)).toHaveLength(0);
  const partial=liquid.retainedAt(lean(0.8)),steep=liquid.retainedAt(lean(1.35));
  expect(partial).toBeGreaterThan(steep);expect(steep).toBeGreaterThanOrEqual(0);
  pan.quaternion.copy(lean(1.35));
  const jets=liquid.discharge(0.70,1/30),released=jets.reduce((s,j)=>s+j.kg,0);
  expect(released).toBeGreaterThan(0);expect(released).toBeLessThanOrEqual(0.70-steep);
  expect(jets.every(j=>Number.isFinite(j.at.length()+j.velocity.length())&&j.kg>0)).toBe(true);
  expect(liquid.discharge(steep,1/30)).toHaveLength(0);
});

test("both staggered serving grips lie on the rolled steel of the real half GN", () => {
  const {pan}=fixture(), carry=new HotPanCarry(pan,"serve"), g=carry.grips();
  const vertical=new Vector3(0,1,0),steel=pan.getObjectByName("asset_nsf_hotel_pan_half_4in")!;
  for(const grip of [g.left,g.right]){
    const hit=new Raycaster(grip.clone().addScaledVector(vertical,0.04),vertical.clone().negate()).intersectObject(steel)[0];
    expect(hit).toBeDefined();expect(hit!.point.distanceTo(grip)).toBeLessThan(0.0041);
  }
});

test("contact registration measures the carry, range and serving pairs on GN flanges and keeps the full base out of the grasp", () => {
  const { pan, carry } = fixture(), world = new SpatialContactWorld(), grasp = new GraspContacts(world);
  const solids = visibleSolids(pan), id = "soup-pan";
  expect(solids).toHaveLength(9);
  world.registerAgent(vesselAgentDef(id, [0, 0, 0], solids));
  pan.updateWorldMatrix(true, true);
  world.detachVessel(id, kitchenLocalPoseFromThreeMatrix(pan.matrixWorld));
  const registered = grasp.measure(id, pan);
  expect(registered.length).toBeGreaterThan(1);
  const hardware = pan.getObjectByName("asset_nsf_hotel_pan_half_4in");
  if (!(hardware instanceof Mesh)) throw new Error("Missing GN steel mesh");
  const touchedSolids = (point: Vector3) =>
    world.solidsNear(id, kitchen(pan.worldToLocal(point.clone())), 0).map((hit) => hit.shape);
  // The contact world is measured at spawn, before service changes hands.
  for (const grips of [carry.grips(), new HotPanCarry(pan, "range").grips(), new HotPanCarry(pan, "serve").grips()]) {
    for (const point of [grips.left, grips.right]) {
      const touched = touchedSolids(point);
      expect(touched.length).toBeGreaterThan(0);
      expect(touched.every((i) => registered.includes(i))).toBe(true);
    }
  }
  const floor = touchedSolids(hardware.localToWorld(new Vector3(0.1625, 0.0015, -0.1325)));
  expect(floor.length).toBeGreaterThan(0);
  expect(floor.some((i) => registered.includes(i))).toBe(false);
  expect(touchedSolids(hardware.localToWorld(new Vector3(0.1625, 0.098, -0.1325)))).toHaveLength(0);
  expect(hardware.children.filter((node) => node.name.startsWith("gn_"))).toHaveLength(6);
  const position = hardware.geometry.getAttribute("position"), index = hardware.geometry.getIndex()!;
  expect(index.count / 3).toBe(108);
  for (let triangle = 0; triangle < index.count; triangle += 3) {
    const centre = new Vector3();
    for (let corner = 0; corner < 3; corner++) {
      centre.add(new Vector3().fromBufferAttribute(position, index.getX(triangle + corner)));
    }
    const point = kitchen(pan.worldToLocal(hardware.localToWorld(centre.divideScalar(3))));
    const distances = solids.map((steel) => solidGap(steel, null, { kind: "sphere", c: point, r: 0 }, null).gap);
    expect(Math.min(...distances)).toBeLessThan(1e-7);
  }
});
