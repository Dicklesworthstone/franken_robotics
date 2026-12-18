import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { ARCHETYPE_CATALOG, stepRobotMechanics } from "./kitchen/frankensim_physics";
import { BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type PlanarSubstep, type Vec3 } from "./kitchen/lie_fleet";

const planarIdle = {
  source: "idle", frame_seq: 0, latency_ms: 0, speed_mps: 0,
  steering_rad: 0, accel_mps2: 0, collision_risk: 0,
};

function planarPair() {
  const fleet = new CommissaryFleetController({
    ...BUILTIN_COMMISSARY, room_width_m: 24, room_depth_m: 24, static_aabbs: [],
  }, "patrol", undefined, false);
  const tug = fleet.robots.find(r => r.archetype_id === "ackermann")!;
  const other = fleet.robots.find(r => r.archetype_id === "mobile-manipulator")!;
  for (const r of [...fleet.robots]) {
    if (r !== tug && r !== other) fleet.removeRobot(r.id);
  }
  for (const r of [tug, other]) {
    r.yaw_rad = r.pitch_rad = r.roll_rad = 0;
    r.pose = { t: [12, r === tug ? 12 : 20, 0], q: quatFromRpy(0, 0, 0) };
    r.linear_vel_mps = [0, 0, 0];
    r.angular_vel_rps = [0, 0, 0];
    fleet.setTaskPath(r.id, [[...r.pose.t]], "stay", { yaw: 0, toleranceM: 0.05 });
  }
  return { fleet, tug, other };
}

test("TS fleet keeps an early wall hit with its own point and clears it next frame", () => {
  const s = ARCHETYPE_CATALOG.ackermann!;
  const inset = Math.max(s.hull_half_len_m, 0.48 * s.wheelbase_m, s.hull_half_wid_m, s.collision_radius_m) + 0.051;
  for (const hz of [30, 60]) for (const left of [true, false]) {
    const { fleet, tug, other } = planarPair();
    tug.pose.t[0] = left ? inset : 24 - inset;
    tug.linear_vel_mps = [left ? -0.8 : 0.8, 0, 0];
    fleet.setTaskPath(tug.id, [[left ? 4 : 20, 12, 0]], "away", { yaw: 0, toleranceM: 0.05 });
    const trace: PlanarSubstep[] = [];
    const frame = fleet.step(1 / hz, planarIdle, undefined, "log", trace);
    assert.equal(frame.engine_backend, "ts-delassus-se3-fallback");
    const samples = trace.filter(s => s.robotId === tug.id);
    expect(samples.map(s => s.index)).toEqual([0, 1, 2, 3]);
    expect(samples[3]!.forceN).toBe(0);
    const hit = frame.robots.find(r => r.id === tug.id)!;
    expect(hit.mechanics.contact.bumper_force_n).toBeGreaterThan(1);
    expect(hit.mechanics.contact.bumper_force_n).toBe(Math.max(...samples.map(s => s.forceN)));
    expect(hit.contact_point_world_m![0]).toBeCloseTo(left ? 0.05 : 23.95, 9);
    expect(hit.wm_fusion.shield_active).toBe(true);
    expect(frame.robots.find(r => r.id === other.id)!.mechanics.contact.bumper_force_n).toBe(0);
    fleet.removeRobot(other.id);
    const clear = fleet.step(1 / hz, planarIdle).robots[0]!;
    expect(clear.mechanics.contact.bumper_force_n).toBe(0);
    expect(clear.contact_point_world_m).toBeNull();
  }
});

test("TS fleet reports peak and final slip separately for each robot", () => {
  for (const hz of [30, 60]) {
    const { fleet, tug, other } = planarPair();
    tug.linear_vel_mps = [0, 0.7, 0];
    const trace: PlanarSubstep[] = [];
    const frame = fleet.step(1 / hz, planarIdle, undefined, "log", trace);
    assert.equal(frame.engine_backend, "ts-delassus-se3-fallback");
    const wheel = frame.robots.find(r => r.id === tug.id)!.mechanics.contact;
    expect(wheel.step_peak_slip_ratio!).toBeGreaterThan(0.08);
    expect(wheel.step_peak_slip_ratio).toBe(Math.max(...trace.filter(s => s.robotId === tug.id).map(s => s.slip)));
    expect(wheel.slip_ratio).toBe(0);
    expect(frame.robots.find(r => r.id === other.id)!.mechanics.contact.step_peak_slip_ratio).toBe(0);
    const next = fleet.step(1 / hz, planarIdle).robots.find(r => r.id === tug.id)!;
    expect(next.mechanics.contact.step_peak_slip_ratio).toBe(0);
  }
});

test("TS wall and corner replay keeps the strongest contact with its own point", () => {
  const s = ARCHETYPE_CATALOG.ackermann!;
  const width = Math.max(0.16, s.hull_half_wid_m, s.collision_radius_m);
  const length = Math.max(width, s.hull_half_len_m, 0.48 * s.wheelbase_m);
  let distinctContacts = 0;
  for (const hz of [30, 60]) for (const side of [-1, 1]) {
    for (const gap of [0.001, 0.003, 0.005, 0.009, 0.012, 0.017]) {
      const { fleet, tug, other } = planarPair();
      fleet.removeRobot(other.id);
      const inset = length + 0.051;
      tug.pose.t = [side < 0 ? inset : 24 - inset, width + 0.05 + gap, 0];
      tug.linear_vel_mps = [side * 0.8, -0.57, 0];
      fleet.setTaskPath(tug.id, [[side < 0 ? 4 : 20, 12, 0]], "away", { yaw: 0, toleranceM: 0.05 });
      for (let i = 0; i < 3; i++) {
        const trace: PlanarSubstep[] = [];
        const frame = fleet.step(1 / hz, planarIdle, undefined, "log", trace);
        assert.equal(frame.engine_backend, "ts-delassus-se3-fallback");
        expect(trace).toHaveLength(4);
        const packet = frame.robots[0]!;
        const contact = packet.mechanics.contact;
        const peak = trace.reduce((a, b) => b.forceN > a.forceN ? b : a);
        if (trace.some(t => t.forceN > 1 && t.forceN < peak.forceN && t.index > peak.index)) distinctContacts++;
        expect(contact.bumper_force_n).toBe(peak.forceN);
        expect(packet.contact_point_world_m).toEqual(peak.forceN > 1 ? peak.point : null);
        if (peak.forceN > 1) expect(packet.wm_fusion.shield_active).toBe(true);
        expect(contact.slip_ratio).toBe(trace[3]!.slip);
        expect(contact.step_peak_slip_ratio).toBe(Math.max(...trace.map(t => t.slip)));
        if (process.env.FROB_TRACE_CONTACTS === "1") {
          console.log(JSON.stringify({ hz, side, gap, tick: frame.tick, id: tug.id, trace,
            point: packet.contact_point_world_m, force: contact.bumper_force_n,
            slip: contact.slip_ratio, peakSlip: contact.step_peak_slip_ratio, shield: packet.wm_fusion.shield_active }));
        }
      }
    }
  }
  expect(distinctContacts).toBeGreaterThan(0);
});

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
test("a clipped Optimus resumes at its admitted suspension while the neighboring G1 continues freely", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const dt = 1 / 30, halfStep = dt / 2;
  const input = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
  function driving() {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
    fleet.removeRobot("quad-arm-01");
    for (const [i, r] of fleet.robots.entries()) {
      const y = 2.5 + i * 7;
      r.pose = {t: [6.2, y, 0], q: quatFromRpy(0, 0, 0)};
      r.yaw_rad = 0;
      fleet.setTaskPath(r.id, [[10.2, y, 0]], "Drive down the aisle");
    }
    return fleet;
  }
  const held = driving(), reference = driving();
  let peakPitch = 0, peerPitch = 0;
  held.setMotionAcceptance((from, proposed) => {
    const start = from.robots[0]!.pose_blender_m, next = proposed.robots[0]!.pose_blender_m;
    // Two semi-implicit Euler substeps from rest, with the physical spring
    // targets bounded by 0.11/0.10 rad and 0.024 m in the vehicle solver.
    for (const [a, b, stiffness, limit] of [
      [start.pitch, next.pitch, 42, .11], [start.roll, next.roll, 48, .10], [start.z, next.z, 68, .024],
    ] as const) expect(Math.abs(b - a)).toBeLessThanOrEqual(3 * stiffness * (limit + Math.abs(a)) * halfStep ** 2);
    peakPitch = Math.max(peakPitch, Math.abs(next.pitch - start.pitch));
    return new Map([["optimus-01", 0]]);
  });
  for (let i = 0; i < 16; i++) {
    const sample = held.step(dt, input), free = reference.step(dt, input);
    expect(sample.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const [optimus, peer] = sample.robots, expected = free.robots[1]!;
    expect(optimus!.pose_blender_m.pitch).toBe(0);
    expect(optimus!.velocity.linear_mps).toEqual([0, 0, 0]);
    expect(peer!.pose_blender_m).toEqual(expected.pose_blender_m);
    expect(peer!.velocity).toEqual(expected.velocity);
    peerPitch = Math.max(peerPitch, Math.abs(peer!.pose_blender_m.pitch));
  }
  expect(peakPitch).toBeGreaterThan(.001);
  expect(peerPitch).toBeGreaterThan(.02);
});

test("a failed scene acceptance retries the actual moving chassis spring from its original state", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const idle = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
  const dt = 1 / 30;
  function moving() {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
    for (const r of fleet.robots.slice(1)) fleet.removeRobot(r.id);
    const robot = fleet.robots[0]!;
    robot.pose = {t: [6.2, 1.6, 0], q: quatFromRpy(0, 0, 0)};
    robot.yaw_rad = 0;
    fleet.setTaskPath(robot.id, [[10.2, 1.6, 0]], "Walk to the board");
    fleet.setMotionAcceptance(() => new Map());
    for (let tick = 0; tick < 4; tick++) fleet.step(dt, idle);
    return fleet;
  }
  const original = moving(), retry = moving();
  const before = original.snapshot(), movingBody = before.robots[0]!.pose_blender_m;
  expect(Math.abs(movingBody.pitch)).toBeGreaterThan(.007);
  expect(retry.snapshot().robots[0]!.pose_blender_m).toEqual(movingBody);
  retry.setMotionAcceptance(() => { throw new Error("rejected scene transaction"); });
  expect(() => retry.step(dt, idle)).toThrow("rejected scene transaction");
  expect(retry.snapshot().tick).toBe(before.tick);
  expect(retry.snapshot().robots[0]!.pose_blender_m).toEqual(movingBody);
  retry.setMotionAcceptance(() => new Map());
  const continued = original.step(dt, idle).robots[0]!, repeated = retry.step(dt, idle).robots[0]!;
  expect(Math.abs(continued.pose_blender_m.pitch - movingBody.pitch)).toBeGreaterThan(.003);
  expect(repeated.velocity).toEqual(continued.velocity);
  expect(repeated.pose_blender_m).toEqual(continued.pose_blender_m);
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

test("the steering rack holds straight or slews toward the signed stop in either gear", () => {
  for (const direction of [-1, 1]) for (const yaw of [-1, 0, 1]) {
    const dt = 1 / 120;
    const step = (steer: number, speed: number, command = 0.25 * direction) => stepRobotMechanics({
      spec: ARCHETYPE_CATALOG.ackermann!, dt_s: dt, yaw_rad: 0, vx_body_mps: speed, vy_body_mps: 0, omega_z_rps: 0,
      pitch_rad: 0, pitch_rate_rps: 0, roll_rad: 0, roll_rate_rps: 0, steer_rad: steer,
      cmd_vx_mps: command, cmd_vy_mps: 0, cmd_omega_rps: yaw,
      contact_fx_world_n: 0, contact_fy_world_n: 0, mu_floor: 0.78,
    });
    const first = step(0, 0);
    expect(first.next_steer_rad).toBeCloseTo(direction * yaw * 2.2 * dt, 12);
    if (!yaw) expect(first.next_omega_z_rps).toBe(0);
    // While coasting in the old direction use measured speed until it falls below the deadband.
    expect(step(0, -direction * 0.25).next_steer_rad).toBeCloseTo(-first.next_steer_rad, 12);
    expect(step(0, -direction * 0.120001).next_steer_rad).toBeCloseTo(-first.next_steer_rad, 12);
    expect(step(0, -direction * 0.12).next_steer_rad).toBeCloseTo(first.next_steer_rad, 12);
    expect(step(0, -direction * 0.12, 0).next_steer_rad).toBeCloseTo(-first.next_steer_rad, 12);
    expect(step(0, -direction * 0.01, 0).next_steer_rad).toBeCloseTo(-first.next_steer_rad, 12);
    expect(step(direction * yaw * 0.575, direction * 0.25).next_steer_rad).toBeCloseTo(direction * yaw * 0.58, 12);
  }
});

test("Ackermann steering preserves the requested yaw sign when reversing", () => {
  const dt = 1 / 120;
  const spec = ARCHETYPE_CATALOG.ackermann!;
  for (const sign of [-1, 1]) {
    const state = {
      spec, dt_s: dt, yaw_rad: 0, vx_body_mps: 0, vy_body_mps: 0, omega_z_rps: 0,
      pitch_rad: 0, pitch_rate_rps: 0, roll_rad: 0, roll_rate_rps: 0, steer_rad: 0,
      cmd_vx_mps: 0, cmd_vy_mps: 0, cmd_omega_rps: 0,
      contact_fx_world_n: 0, contact_fy_world_n: 0, mu_floor: 0.78,
    };
    for (const direction of [-1, 1, -1]) {
      state.cmd_vx_mps = 0.25 * direction;
      state.cmd_omega_rps = 0.1 * sign;
      for (let i = 0; i < 360; i++) {
        const m = stepRobotMechanics(state);
        assert(Math.abs(m.next_steer_rad - state.steer_rad) <= 2.2 * dt + 1e-12);
        assert(Math.abs(m.next_steer_rad) <= 0.58);
        state.vx_body_mps = m.next_vx_body_mps;
        state.vy_body_mps = m.next_vy_body_mps;
        state.omega_z_rps = m.next_omega_z_rps;
        state.steer_rad = m.next_steer_rad;
        state.pitch_rad = m.next_pitch_rad;
        state.pitch_rate_rps = m.next_pitch_rate_rps;
        state.roll_rad = m.next_roll_rad;
        state.roll_rate_rps = m.next_roll_rate_rps;
      }
      expect(direction * state.vx_body_mps).toBeGreaterThan(0.12);
      expect(sign * state.omega_z_rps).toBeGreaterThan(0);
      expect(direction * sign * state.steer_rad).toBeGreaterThan(0);
    }
  }
});

test("the TypeScript fallback backs the Ackermann out of a bay from both heading errors", () => {
  for (const sign of [-1, 1]) {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "patrol", undefined, false);
    const robot = fleet.robots.find(r => r.archetype_id === "ackermann")!;
    for (const peer of [...fleet.robots]) if (peer !== robot) fleet.removeRobot(peer.id);
    robot.yaw_rad = 0.05 * sign;
    robot.pose = {t: [12, 10 + 0.03 * sign, 0], q: quatFromRpy(0, 0, robot.yaw_rad)};
    const goal: Vec3 = [10, 10, 0];
    fleet.setTaskPath(robot.id, [goal], "egress", {yaw: 0, toleranceM: 0.05,
      reverseApproach: true, faceDockOnApproach: "throughout"});
    let reverse = 0;
    for (let i = 0; i < 900 && !fleet.isTaskDocked(robot.id); i++) {
      const frame = fleet.step(1 / 30, planarIdle);
      assert.equal(frame.engine_backend, "ts-delassus-se3-fallback");
      assert.equal(frame.robots[0]!.mechanics.contact.bumper_force_n, 0);
      reverse += Math.max(0, -robot.linear_vel_mps[0]) / 30;
    }
    expect(fleet.isTaskDocked(robot.id)).toBe(true);
    expect(Math.abs(robot.yaw_rad)).toBeLessThan(0.035);
    expect(reverse).toBeGreaterThan(1.9);
    expect(Math.hypot(robot.pose.t[0] - goal[0], robot.pose.t[1] - goal[1])).toBeLessThanOrEqual(0.05);
  }
});
