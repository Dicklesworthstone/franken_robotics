import {beforeAll, expect, test} from "bun:test";
import {Quaternion, Vector3} from "three";
import {TROT} from "./figures/bodies";
import {QUAD_ARM} from "./figures/quad-arm";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {ARCHETYPE_CATALOG, WET_FLOOR_MU} from "./kitchen/frankensim_physics";
import {BUILTIN_COMMISSARY, CommissaryFleetController} from "./kitchen/lie_fleet";
import {SOLE_FLOOR_MARGIN_M} from "./kitchen/sole_contact";

beforeAll(async () => { expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined(); });
const idle = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
type Maneuver = "forward" | "reverse" | "turn" | "pivot" | "still" | "wet";
type Reading = {center: Vector3; rotation: Quaternion; gap: number};
const down = new Vector3(0, -1, 0);

// Compare the same rubber material at the two ends of the solver step. A
// rotating spherical paw can translate horizontally while rolling without slip.
function tangentialTravel(a: Reading, b: Reading, radius: number) {
  const material = down.clone().applyQuaternion(a.rotation.clone().invert())
    .add(down.clone().applyQuaternion(b.rotation.clone().invert())).normalize().multiplyScalar(radius);
  const before = material.clone().applyQuaternion(a.rotation).add(a.center);
  const after = material.applyQuaternion(b.rotation).add(b.center);
  return Math.hypot(after.x - before.x, after.z - before.z);
}

function maneuver(mode: Maneuver) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const dog = fleet.robots.find(r => r.archetype_id === "quad-arm")!, id = dog.id;
  for (const peer of [...fleet.robots]) if (peer !== dog) fleet.removeRobot(peer.id);
  if (mode === "wet") {
    // Centre all four native samples on the measured grease patch before the reverse.
    dog.pose.t = [7.35, 8.7, 0];
    fleet.toggleHazard("wet_floor", true);
  }
  const [x, y] = dog.pose.t, yaw = dog.yaw_rad;
  const reverse = mode === "reverse" || mode === "wet";
  if (mode === "pivot") fleet.setTaskPath(id, [[x, y, 0]], "Turn at the shelf", {yaw: yaw + 1.35, toleranceM: 0.035, faceDockOnApproach: true});
  else if (mode !== "still") {
    const direction = yaw + (reverse ? Math.PI : mode === "turn" ? 1.5 : 0);
    fleet.setTaskPath(id, [[x + 2 * Math.cos(direction), y + 2 * Math.sin(direction), 0]], "Cross the aisle",
      reverse ? {yaw, toleranceM: 0.035, faceDockOnApproach: true} : undefined);
  }
  const cad = new KitchenCadFleet();
  cad.sync(fleet.snapshot().robots, id, null, false);
  const rig = cad.visuals.get(id)!;
  const paws = rig.posed.filter(p => p.link.name.endsWith(".shank")).map(shank => {
    const paw = shank.link.parts.find(p => p.s === "ball" && p.m === "rubber")!;
    const thigh = rig.posed[shank.link.parent]!;
    const eye = thigh.moving.find(p => p.part.s === "ball" && p.part.span)!.mesh;
    const pin = shank.node.worldToLocal(eye.getWorldPosition(new Vector3()));
    const read = (): Reading => {
      const center = shank.node.localToWorld(new Vector3(...paw.p));
      return {center, rotation: shank.node.getWorldQuaternion(new Quaternion()), gap: center.y - paw.d[0]};
    };
    return {shank, eye, pin, radius: paw.d[0], read, prior: read(), continuous: 0};
  });
  expect(paws).toHaveLength(4);
  let longStance = 0, plantedCount = 0, lifted = 0, minGap = Infinity, wetCount = 0, wetTravel = 0, peakSlip = 0, pinError = 0;
  let maxGroundStep = 0, peakYaw = 0, rootDistance = 0, finalYaw = yaw, signedDistance = 0, oldX = x, oldY = y;
  for (let i = 1; i <= 94; i++) {
    const packet = fleet.step(1 / 32, idle), r = packet.robots[0]!;
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    // The twelve driven leg axes belong to this same four-legged CAD body.
    expect(Object.keys(r.joints.leg_angles_rad ?? {}).length).toBe(12);
    cad.sync([r], id, null, false);
    const pos = r.pose_blender_m, contact = r.mechanics.contact;
    rootDistance += Math.hypot(pos.x - oldX, pos.y - oldY);
    signedDistance = (pos.x - x) * Math.cos(yaw) + (pos.y - y) * Math.sin(yaw);
    oldX = pos.x; oldY = pos.y; finalYaw = pos.yaw - yaw;
    peakYaw = Math.max(peakYaw, Math.abs(r.velocity.angular_rps[2]));
    peakSlip = Math.max(peakSlip, contact.slip_ratio);
    for (const p of paws) {
      const s = p.read();
      lifted = Math.max(lifted, s.gap); minGap = Math.min(minGap, s.gap);
      const travel = tangentialTravel(p.prior, s, p.radius);
      if (p.prior.gap < 0.008 && s.gap < 0.008 && contact.slip_ratio < 1e-6) {
        p.continuous += travel;
        longStance = Math.max(longStance, p.continuous);
        if (p.prior.gap <= SOLE_FLOOR_MARGIN_M && s.gap <= SOLE_FLOOR_MARGIN_M) {
          maxGroundStep = Math.max(maxGroundStep, travel);
          plantedCount++;
        }
      } else p.continuous = 0;
      if (contact.mu_floor <= WET_FLOOR_MU + 1e-6 && contact.slip_ratio > 0.05 &&
          p.prior.gap < 0.008 && s.gap < 0.008) { wetCount++; wetTravel += travel; }
      const rod = p.eye.getWorldPosition(new Vector3());
      pinError = Math.max(pinError, p.shank.node.localToWorld(p.pin.clone()).distanceTo(rod));
      p.prior = s;
    }
  }
  cad.sync([], "", null, false);
  return {longStance, plantedCount, lifted, minGap, wetCount, wetTravel, peakSlip, pinError, maxGroundStep,
    peakYaw, rootDistance, signedDistance, finalYaw};
}

for (const mode of ["forward", "reverse", "turn", "pivot"] as const) {
  test("the arm-dog plants and lifts its four real paw spheres on a native " + mode + " maneuver", () => {
    expect(ARCHETYPE_CATALOG["quad-arm"]!.gait_period_s).toBe(TROT.period);
    expect(QUAD_ARM.cycle).toBeCloseTo(10 * TROT.period, 12);
    const r = maneuver(mode);
    expect(r.plantedCount).toBeGreaterThan(140);
    // The moving turn briefly saturates the dry drive during acceleration.
    // Preserve that native result while checking only supported dry intervals above.
    if (mode === "turn") {
      expect(r.peakSlip).toBeGreaterThan(0.001);
      expect(r.peakSlip).toBeLessThan(0.01);
    } else expect(r.peakSlip).toBeLessThan(1e-6);
    expect(r.longStance).toBeLessThan(0.008);
    expect(r.maxGroundStep).toBeLessThan(0.002);
    expect(r.lifted).toBeGreaterThan(0.070);
    expect(r.minGap).toBeGreaterThan(-0.00001);
    expect(r.pinError).toBeLessThan(2e-7);
    if (mode === "pivot") expect(r.rootDistance).toBeLessThan(0.00001);
    else expect(r.rootDistance).toBeGreaterThan(1.4);
    if (mode === "turn" || mode === "pivot") {
      expect(r.finalYaw).toBeGreaterThan(1.2);
      expect(r.peakYaw).toBeGreaterThan(1.5);
    } else expect((mode === "reverse" ? -1 : 1) * r.signedDistance).toBeGreaterThan(1.4);
  });
}

test("a settled parked arm-dog retains all four admitted material contacts", () => {
  const r = maneuver("still");
  expect(r.plantedCount).toBe(4 * 94);
  expect(r.longStance).toBeLessThan(1e-8);
  expect(r.maxGroundStep).toBeLessThan(1e-8);
  expect(r.rootDistance).toBeLessThan(1e-8);
  expect(r.pinError).toBeLessThan(2e-7);
});

test("a traction-limited arm-dog driven backwards on the real spill slides tangentially but supports its paws", () => {
  const r = maneuver("wet");
  expect(r.peakSlip).toBeGreaterThan(0.2);
  expect(r.wetCount).toBeGreaterThan(8);
  expect(r.wetTravel).toBeGreaterThan(0.025);
  expect(r.signedDistance).toBeLessThan(-1.3);
  expect(r.minGap).toBeGreaterThan(-0.00001);
  expect(r.pinError).toBeLessThan(2e-7);
});
