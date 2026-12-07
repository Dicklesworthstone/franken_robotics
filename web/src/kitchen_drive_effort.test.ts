import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type Vec3 } from "./kitchen/lie_fleet";

test("the native fleet packet displays solved planar drive effort and signed power", async () => {
  const bindings = await initKitchenWasm();
  assert(bindings?.WasmKitchenPhysics, "the kitchen must ship its native solver");
  const fleet = new CommissaryFleetController();
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  const wm = {
    collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0.72,
    source: "neutral", frame_seq: 0, latency_ms: 0,
  };
  let peakForce = 0;
  for (let tick = 0; tick < 30; tick++) {
    const packet = fleet.step(1 / 30, wm);
    assert.equal(packet.engine_backend, "rust-wasm-delassus-frob-lie");
    const [robot] = packet.robots;
    assert(robot);
    const { contact, actuators } = robot.mechanics;
    const [forward, lateral, yaw] = actuators;
    assert(forward && "force_n" in forward && lateral && "force_n" in lateral && yaw && "torque_nm" in yaw);
    assert.equal(forward.force_n, contact.traction_fx_n);
    assert.equal(lateral.force_n, contact.traction_fy_n);
    const traction = Math.hypot(forward.force_n, lateral.force_n);
    expect(traction).toBeCloseTo(contact.traction_force_n, 8);
    expect(traction).toBeLessThanOrEqual(Math.min(forward.max_force_n, contact.friction_cone_limit_n) + 1e-8);
    expect(contact.friction_utilization).toBeCloseTo(traction / contact.friction_cone_limit_n, 9);
    expect(robot.lie_control.power_w).toBeCloseTo(forward.power_w + lateral.power_w + yaw.power_w, 7);
    peakForce = Math.max(peakForce, traction);
  }
  expect(peakForce).toBeGreaterThan(1);
});

test("the shipped solver uses the registered light bodies' mass and yaw inertia", async () => {
  const bindings = await initKitchenWasm();
  assert(bindings?.WasmKitchenPhysics);
  const physics = new bindings.WasmKitchenPhysics();
  const dt = 1 / 120;
  const accel = 1.4;
  try {
    for (const id of ["snake-crawler", "omni-3", "diff-drive", "balancer-2w", "optimus", "g1"]) {
      const spec = ARCHETYPE_CATALOG[id];
      assert(spec, id);
      const body = Float64Array.from([
        1, 7.2, 8.65, 0, 0, 0, 0, spec.hull_half_len_m, spec.hull_half_wid_m,
        spec.mass_kg, spec.inertia_zz_kgm2, spec.wheelbase_m, spec.track_width_m, spec.com_height_m,
        8, 8.65, 0, 0.72, 0, 4, accel,
      ]);
      const state = physics.step_fleet(18, 20, dt, false, body);
      const drive = physics.last_drive_effort();
      const weight = state.slice(11, 15).reduce((sum, load) => sum + load, 0);
      expect(weight).toBeCloseTo(spec.mass_kg * 9.80665, 8);
      expect(drive[0]!).toBeCloseTo(spec.mass_kg * accel, 8);
      expect(drive[2]!).toBeGreaterThan(0);
      expect(drive[2]!).toBeCloseTo(state[5]! * spec.inertia_zz_kgm2 / dt, 8);
    }
  } finally {
    physics.free?.();
  }
});

test("a carried pot increases axle weight and yaw inertia while preserving the actuator force ceiling", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const dt = 1 / 120;
  const cargoKg = 8;
  const arm: Vec3 = [0.30, 0.20, 0.65];
  const wm = { collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0.9, source: "idle", frame_seq: 0, latency_ms: 0 };
  const drive = (kg: number) => {
    const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, static_aabbs: [] });
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    const robot = fleet.robots[0]!;
    fleet.setRobotArchetype(robot.id, "mecanum");
    robot.pose = { t: [7.2, 8.65, 0], q: quatFromRpy(0, 0, 0) };
    robot.yaw_rad = 0;
    fleet.setTaskPath(robot.id, [[10.5, 8.65, 0]], "Deliver pot");
    const offset: Vec3 = [...arm];
    fleet.setPayload(robot.id, kg, offset);
    offset[0] = 50;
    const packet = fleet.step(dt, wm);
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    return { fleet, id: robot.id, sample: packet.robots[0]! };
  };
  const bare = drive(0).sample;
  const { fleet, id, sample: loaded } = drive(cargoKg);
  expect(loaded.payload).toEqual({ mass_kg: cargoKg, offset_body_m: arm });
  expect(loaded.mass_kg - bare.mass_kg).toBe(cargoKg);
  expect(loaded.inertia_zz_kgm2 - bare.inertia_zz_kgm2).toBeCloseTo(cargoKg * (arm[0] ** 2 + arm[1] ** 2), 9);
  expect(loaded.mechanics.contact.normal_load_total_n - bare.mechanics.contact.normal_load_total_n).toBeCloseTo(cargoKg * 9.80665, 8);
  const bareDrive = bare.mechanics.actuators[0], loadedDrive = loaded.mechanics.actuators[0];
  assert(bareDrive && "force_n" in bareDrive && loadedDrive && "force_n" in loadedDrive);
  expect(loadedDrive.max_force_n).toBeCloseTo(bareDrive.max_force_n, 9);
  expect(loadedDrive.force_n).toBeCloseTo(loadedDrive.max_force_n, 8);
  expect(loaded.velocity.speed_mps).toBeCloseTo(loadedDrive.force_n / loaded.mass_kg * dt, 8);
  expect(loaded.velocity.speed_mps).toBeLessThan(bare.velocity.speed_mps);
  expect(() => fleet.setPayload(id, Number.NaN, arm)).toThrow();
  expect(fleet.snapshot().robots[0]!.payload).toEqual(loaded.payload);
  fleet.setPayload(id, 0);
  const released = fleet.snapshot().robots[0]!;
  expect(released.payload).toBeUndefined();
  expect(released.mass_kg).toBe(bare.mass_kg);
  expect(released.inertia_zz_kgm2).toBe(bare.inertia_zz_kgm2);
});
test("roster edits keep the stationary G1 suspension with its body and give a replacement fresh suspension", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const idle = { source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0 };
  function prepare() {
    const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, static_aabbs: [] }, "service");
    fleet.removeRobot("quad-arm-01");
    const [optimus, g1] = fleet.robots;
    assert(optimus && g1);
    optimus.pose = { t: [6.2, 1.6, 0], q: quatFromRpy(0, 0, 0) };
    optimus.yaw_rad = 0;
    g1.pose = { t: [11.4, 13.2, 0], q: quatFromRpy(0, 0, 0) };
    g1.yaw_rad = 0;
    fleet.setTaskPath(optimus.id, [[10.2, 1.6, 0]], "Carry stock");
    fleet.setTaskPath(g1.id, [g1.pose.t], "Hold position", { yaw: 0, toleranceM: 0.04 });
    for (let i = 0; i < 6; i++) fleet.step(1 / 30, idle);
    expect(Math.abs(optimus.pitch_rad)).toBeGreaterThan(0.02);
    return fleet;
  }
  const reference = prepare(), edited = prepare();
  edited.removeRobot("optimus-01");
  for (let i = 0; i < 6; i++) {
    const ref = reference.step(1 / 30, idle), sample = edited.step(1 / 30, idle);
    expect(sample.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const survivor = ref.robots.find(r => r.id === "g1-01")!;
    expect(sample.robots[0]!.pose_blender_m).toEqual(survivor.pose_blender_m);
    expect(sample.robots[0]!.velocity).toEqual(survivor.velocity);
  }
  const selected = reference.robots[0]!;
  reference.setRobotArchetype(selected.id, "g1");
  selected.pose = { t: [6.2, 1.6, 0], q: quatFromRpy(0, 0, 0) };
  selected.yaw_rad = 0;
  selected.linear_vel_mps = [0, 0, 0];
  selected.angular_vel_rps = [0, 0, 0];
  reference.setTaskPath(selected.id, [selected.pose.t], "Park replacement", { yaw: 0, toleranceM: 0.04 });
  const replacement = reference.step(1 / 30, idle).robots[0]!;
  expect(replacement.velocity.speed_mps).toBe(0);
  expect(replacement.pose_blender_m.pitch).toBe(0);
  expect(replacement.pose_blender_m.roll).toBe(0);
  expect(replacement.pose_blender_m.z).toBe(0);
});
