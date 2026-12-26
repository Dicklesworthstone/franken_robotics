import { describe, expect, test } from "bun:test";
import { roster } from "./figures/archetypes";
import { ARCHETYPE_CATALOG, ARCHETYPE_LIST, DRY_FLOOR_MU, WET_FLOOR_MU, solveFleetMulticontactPgs } from "./kitchen/frankensim_physics";
import { CommissaryFleetController, BUILTIN_COMMISSARY, CAYLEY_BOUND_SQUARED, integrateCayleyBounded, quatFromRpy } from "./kitchen/lie_fleet";
import { FpvWorldModel, initKitchenWasm, isKitchenWasmReady } from "./kitchen/badas_edge";
import { g1Card } from "./figures/g1";
import { optimusCard } from "./figures/optimus";

describe("kitchen SE(3) Lie controller", () => {
  test("navigates all 4 robot morphologies with bounded Cayley admission", () => {
    const fleet = new CommissaryFleetController();
    const initial = fleet.robots.map((r) => [...r.pose.t]);
    const wm = {
      collision_risk: 0.05,
      steering_rad: 0,
      accel_mps2: 0.1,
      speed_mps: 0.9,
      source: "badas-fpv-edge",
      frame_seq: 1,
      latency_ms: 1.5,
    };
    let snap = fleet.snapshot();
    for (let i = 0; i < 90; i++) snap = fleet.step(1 / 30, wm);

    expect(snap.robots.length).toBe(4);
    snap.robots.forEach((robot, idx) => {
      const moved = Math.hypot(robot.pose_blender_m.x - initial[idx]![0]!, robot.pose_blender_m.y - initial[idx]![1]!);
      expect(moved).toBeGreaterThan(0.5);
      expect(Number.isFinite(robot.lie_control.log_error_norm)).toBe(true);
      expect(robot.lie_control.cayley_admitted).toBe(true);
      if (snap.engine_backend === "rust-wasm-delassus-frob-lie") {
        // Native drive power is signed: braking opposes the measured twist.
        const workRate = robot.mechanics.actuators.reduce((sum, a) => sum + a.power_w, 0);
        expect(robot.lie_control.power_w).toBeCloseTo(workRate, 7);
      } else {
        expect(robot.lie_control.power_w).toBeGreaterThanOrEqual(0);
      }
      expect(robot.se3_matrix_row_major.slice(12)).toEqual([0, 0, 0, 1]);
    });
  });

  test("enforces automatic FROB-REF-212 Cayley subdivision for large angular steps", () => {
    const pose = { q: quatFromRpy(0, 0, 0), t: [0, 0, 0] as [number, number, number] };
    const twist = { angular: [0, 0, 8] as [number, number, number], linear: [0.5, 0, 0] as [number, number, number] };
    const { next, substeps, omegaH, admitted } = integrateCayleyBounded(pose, twist, 0.1);
    expect(omegaH * omegaH).toBeGreaterThan(CAYLEY_BOUND_SQUARED);
    expect(substeps).toBeGreaterThan(1);
    expect(admitted).toBe(true);
    expect(Number.isFinite(next.t[0])).toBe(true);
  });

  test("toggling speedrack_aisle triggers AABB avoidance and risk scaling", () => {
    const fleet = new CommissaryFleetController();
    fleet.toggleHazard("speedrack_aisle", true);
    const wmRisk = {
      collision_risk: 0.85,
      steering_rad: 0.25,
      accel_mps2: -1.4,
      speed_mps: 0.25,
      source: "badas-fpv-edge",
      frame_seq: 2,
      latency_ms: 2.0,
    };
    const snap = fleet.step(1 / 30, wmRisk);
    const tug = snap.robots[0]!;
    expect(tug.wm_fusion.speed_scale).toBeLessThan(0.35);
    expect(Math.abs(tug.wm_fusion.evasion_offset_m)).toBeGreaterThan(0.05);
    for (let i = 0; i < 120; i++) {
      const s = fleet.step(1 / 30, wmRisk);
      const p = s.robots[0]!.pose_blender_m;
      const inX = p.x > 6.95 && p.x < 7.65;
      const inY = p.y > 7.2 && p.y < 7.9;
      expect(inX && inY).toBe(false);
    }
  });
});

describe("FpvWorldModel visual risk evaluator", () => {
  test("detects high collision risk and directional steering bias from textured RGB FPV pixels", () => {
    const wm = new FpvWorldModel();
    const w = 64, h = 64;
    const clear = new Uint8Array(w * h * 3).fill(180);
    const p1 = wm.infer(clear, w, h, 1);
    expect(p1.collision_risk).toBeLessThan(0.2);

    const clutteredLeft = new Uint8Array(w * h * 3).fill(180);
    for (let y = 24; y < 56; y++) {
      for (let x = 14; x < 32; x++) {
        const o = (y * w + x) * 3;
        const stripe = ((x + y) % 2) * 200;
        clutteredLeft[o] = 220;
        clutteredLeft[o + 1] = Math.min(90, stripe);
        clutteredLeft[o + 2] = 20;
      }
    }
    const p2 = wm.infer(clutteredLeft, w, h, 2);
    expect(p2.collision_risk).toBeGreaterThan(p1.collision_risk);
    expect(Math.abs(p2.steering_rad)).toBeGreaterThan(0.01);
    const expectedWmSource = isKitchenWasmReady() ? "badas-rust-wasm-hyper-kernel" : "badas-fpv-edge";
    expect(p2.model_source).toBe(expectedWmSource);
    expect(p2.patch_risk_16x16.length).toBe(256);
    expect(p2.candidate_trajectories.length).toBe(6);
    expect(p2.candidate_trajectories.filter((a) => a.chosen).length).toBe(1);
    const probSum = p2.candidate_trajectories.reduce((s, a) => s + (a.prob ?? 0), 0);
    expect(probSum).toBeGreaterThan(0.95);
    expect(p2.window_fill).toBe(2);
    expect(p2.window_capacity).toBe(16);
  });
});

describe("The landing-page fleet in kitchen physics", () => {
  test("all archetypes simulate with finite Lie + DC actuator + Coulomb contact states", () => {
    expect(ARCHETYPE_LIST.map(row => row.id)).toEqual(roster.map(row => row.id));
    const fleet = new CommissaryFleetController();
    const wm = {
      collision_risk: 0.08,
      steering_rad: 0.04,
      accel_mps2: 0.15,
      speed_mps: 0.9,
      source: "badas-fpv-edge",
      frame_seq: 1,
      latency_ms: 1.2,
    };

    for (const arch of ARCHETYPE_LIST) {
      fleet.reset();
      fleet.setRobotArchetype("ackermann-tug-01", arch.id);
      const start = fleet.snapshot().robots[0]!.pose_blender_m;
      let snap = fleet.snapshot();
      for (let i = 0; i < 45; i++) snap = fleet.step(1 / 30, wm);
      const r = snap.robots[0]!;
      const moved = Math.hypot(r.pose_blender_m.x - start.x, r.pose_blender_m.y - start.y);
      expect(r.archetype_id).toBe(arch.id);
      expect(moved).toBeGreaterThan(0.2);
      expect(r.lie_control.cayley_admitted).toBe(true);
      expect(r.mechanics.actuators.length).toBeGreaterThanOrEqual(2);
      expect(r.mechanics.contact.mu_floor).toBe(DRY_FLOOR_MU);
      expect(r.mechanics.contact.normal_load_total_n).toBeGreaterThan(100);
      expect(r.mechanics.contact.traction_force_n).toBeLessThanOrEqual(r.mechanics.contact.friction_cone_limit_n + 1e-6);
    }
  });

  test("the first material reading on a replacement body matches the four Rust patches on dry, greasy and split tile", async () => {
    const {initKitchenWasm} = await import("./kitchen/badas_edge");
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const still = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
    for (const [x, y, yaw, uniform] of [[7.362, 4.2, Math.PI / 2, DRY_FLOOR_MU],
      [7.35, 8.4, 0, WET_FLOOR_MU], [8.12, 8.4, 0.47, null]] as const) {
      const fleet = new CommissaryFleetController(undefined, "service"), id = "optimus-01";
      for (const peer of [...fleet.robots]) if (peer.id !== id) fleet.removeRobot(peer.id);
      const initial = fleet.robots[0]!;
      initial.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
      initial.yaw_rad = yaw;
      fleet.toggleHazard("wet_floor", true);
      fleet.setRobotArchetype(id, "g1");
      fleet.setTaskPath(id, [[x, y, 0]], "Hold on the measured tile", {yaw, toleranceM: 0.02});
      const predicted = fleet.snapshot().robots[0]!.mechanics.contact;
      const packet = fleet.step(1 / 60, still), solved = packet.robots[0]!.mechanics.contact;
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      expect(packet.robots[0]!.velocity.speed_mps).toBeLessThan(1e-9);
      for (const key of ["fl_mu", "fr_mu", "rl_mu", "rr_mu", "mu_floor", "friction_cone_limit_n"] as const)
        expect(predicted[key]!).toBeCloseTo(solved[key]!, 8);
      if (uniform !== null) expect(predicted.mu_floor).toBeCloseTo(uniform, 9);
      else expect(Math.max(solved.fl_mu!, solved.fr_mu!, solved.rl_mu!, solved.rr_mu!) -
        Math.min(solved.fl_mu!, solved.fr_mu!, solved.rl_mu!, solved.rr_mu!)).toBeGreaterThan(0.2);
    }
  });

  test("reselecting the same moving model retains its accepted motors and payload on the local dry or wet floor", async () => {
    const {initKitchenWasm} = await import("./kitchen/badas_edge");
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const input = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
    for (const [x, y, expected] of [[7.362, 4.2, DRY_FLOOR_MU], [7.35, 8.4, WET_FLOOR_MU]] as const) {
      const fleet = new CommissaryFleetController(undefined, "service"), id = "g1-01";
      for (const peer of [...fleet.robots]) if (peer.id !== id) fleet.removeRobot(peer.id);
      const r = fleet.robots[0]!;
      r.pose.t = [x, y, 0];
      fleet.toggleHazard("wet_floor", true);
      fleet.setRobotArchetype(id, "g1");
      expect(fleet.snapshot().robots[0]!.mechanics.contact.mu_floor).toBeCloseTo(expected, 9);
      fleet.setPayload(id, 1.25, [0.2, 0, 0.4]);
      fleet.setTaskPath(id, [[x + 1, y + 0.7, 0]], "Carry across the aisle");
      let packet = fleet.snapshot();
      for (let i = 0; i < 5; i++) packet = fleet.step(1 / 60, input);
      const moving = packet.robots[0]!;
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      expect(moving.velocity.speed_mps).toBeGreaterThan(0.04);
      expect(Object.keys(moving.joints.leg_angles_rad!).length).toBe(12);
      fleet.setRobotArchetype(id, "g1");
      const same = fleet.snapshot().robots[0]!;
      expect(same.mechanics.contact.mu_floor).toBeCloseTo(expected, 8);
      expect(same.mechanics.contact.traction_force_n).toBe(moving.mechanics.contact.traction_force_n);
      expect(same.joints).toEqual(moving.joints);
      expect(same.velocity).toEqual(moving.velocity);
      expect(same.payload).toEqual({mass_kg: 1.25, offset_body_m: [0.2, 0, 0.4]});
    }
  });

  test("spawning extra robot & toggling wet floor updates friction coefficient", () => {
    const fleet = new CommissaryFleetController();
    const spawnedId = fleet.addRobot("humanoid");
    expect(fleet.robots.length).toBe(5);
    fleet.toggleHazard("wet_floor", true);
    const snap = fleet.step(1 / 30, {
      collision_risk: 0.1,
      steering_rad: 0,
      accel_mps2: 0,
      speed_mps: 0.85,
      source: "badas-fpv-edge",
      frame_seq: 3,
      latency_ms: 1.0,
    });
    const hum = snap.robots.find((r) => r.id === spawnedId)!;
    expect(hum.archetype_id).toBe("humanoid");
    // Place robot into the wet spill zone [6.55..8.15, 7.2..10.2] to verify spatially varying floor friction
    const humInternal = fleet.robots.find((r) => r.id === spawnedId)!;
    humInternal.pose.t[0] = 7.35;
    humInternal.pose.t[1] = 8.4;
    const wetSnap = fleet.step(1 / 30, {
      collision_risk: 0.4,
      steering_rad: 0.1,
      accel_mps2: 0,
      speed_mps: 0.7,
      source: "badas-fpv-edge",
      frame_seq: 4,
      latency_ms: 1.0,
    });
    const humWet = wetSnap.robots.find((r) => r.id === spawnedId)!;
    expect(humWet.mechanics.contact.mu_floor).toBeCloseTo(WET_FLOOR_MU, 2);
  });

  test("MuJoCo PGS multi-contact enforces zero pass-through, momentum transfer & glancing spin", () => {
    const heavy = {
      id: "heavy",
      x: 5.0,
      y: 5.0,
      yaw: 0,
      vxWorld: 1.2,
      vyWorld: 0,
      omegaZ: 0,
      mass: 50,
      inertiaZ: 3.0,
      halfLen: 0,
      radius: 0.35,
    };
    const light = {
      id: "light",
      x: 5.65, // overlapping by 0.05m head-on
      y: 5.0,
      yaw: Math.PI,
      vxWorld: -1.2,
      vyWorld: 0,
      omegaZ: 0,
      mass: 15,
      inertiaZ: 0.8,
      halfLen: 0,
      radius: 0.35,
    };
    const pBefore = heavy.mass * heavy.vxWorld + light.mass * light.vxWorld;
    solveFleetMulticontactPgs([heavy, light], [], 15, 19, 0.016);
    const pAfter = heavy.mass * heavy.vxWorld + light.mass * light.vxWorld;
    expect(Math.abs(pAfter - pBefore)).toBeLessThan(1e-6);
    expect(Math.hypot(heavy.x - light.x, heavy.y - light.y)).toBeGreaterThanOrEqual(0.7 - 0.001);
    expect(light.vxWorld).toBeGreaterThan(0); // light robot rebounds rightward!

    // Off-center glancing impact imparts real yaw torque
    const carA = { ...heavy, halfLen: 0.4, radius: 0.32, x: 5.0, y: 5.0, vxWorld: 1.4, vyWorld: 0, omegaZ: 0 };
    const carB = { ...light, halfLen: 0.35, radius: 0.32, x: 5.62, y: 5.28, yaw: 0, vxWorld: -1.2, vyWorld: 0, omegaZ: 0 };
    solveFleetMulticontactPgs([carA, carB], [], 15, 19, 0.016);
    expect(Math.abs(carA.omegaZ) + Math.abs(carB.omegaZ)).toBeGreaterThan(0.05);
  });

  test("fleet maintains strict non-penetration across opposing multi-robot corridor traffic", () => {
    const fleet = new CommissaryFleetController();
    const wm = {
      collision_risk: 0.05,
      steering_rad: 0,
      accel_mps2: 0,
      speed_mps: 1.0,
      source: "badas-fpv-edge",
      frame_seq: 1,
      latency_ms: 1.0,
    };
    // Direct opposing traffic along spine
    fleet.setGoalWaypoint("ackermann-tug-01", "dish_pit_return");
    fleet.setGoalWaypoint("quadruped-spot-01", "receiving_dock_entry");
    for (let k = 0; k < 240; k++) {
      const s = fleet.step(1 / 30, wm);
      for (let i = 0; i < s.robots.length; i++) {
        for (let j = i + 1; j < s.robots.length; j++) {
          const a = s.robots[i]!.pose_blender_m;
          const b = s.robots[j]!.pose_blender_m;
          expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThan(0.32);
        }
      }
    }
  });

  test("choreographed scenarios activate hazards, traction components & exact contact points", () => {
    const fleet = new CommissaryFleetController();
    const wm = {
      collision_risk: 0.1,
      steering_rad: 0.12,
      accel_mps2: 0.1,
      speed_mps: 1.0,
      source: "badas-fpv-edge",
      frame_seq: 1,
      latency_ms: 1.0,
    };
    fleet.setScenario("wet_skid");
    expect(fleet.hazards.wet_floor).toBe(true);
    for (let k = 0; k < 60; k++) {
      const s = fleet.step(1 / 30, wm);
      for (const r of s.robots) {
        expect(Number.isFinite(r.mechanics.contact.traction_fx_n)).toBe(true);
        expect(Number.isFinite(r.mechanics.contact.traction_fy_n)).toBe(true);
        expect(r.raw_subgoal_blender_m).toBeDefined();
      }
    }
    fleet.setScenario("squeeze");
    expect(fleet.hazards.speedrack_aisle).toBe(true);
  });

  test("isolates WM inference strictly to focal_robot while peers remain baseline", () => {
    const fleet = new CommissaryFleetController();
    const wmHigh = {
      collision_risk: 0.91,
      steering_rad: 0.35,
      accel_mps2: -1.2,
      speed_mps: 0.25,
      source: "badas-fpv-edge",
      frame_seq: 42,
      latency_ms: 1.8,
    };
    const targetId = fleet.robots[1]!.id;
    fleet.selectFocal(targetId);
    const snap = fleet.step(1 / 30, wmHigh);
    const focal = snap.robots.find((r) => r.id === targetId)!;
    const peers = snap.robots.filter((r) => r.id !== targetId);
    expect(focal.wm_fusion.used_wm).toBe(true);
    expect(focal.wm_fusion.source).toBe("badas-fpv-edge");
    expect(focal.wm_fusion.frame_seq).toBe(42);
    for (const p of peers) {
      expect(p.wm_fusion.used_wm).toBe(false);
      expect(p.wm_fusion.source).toBe("baseline");
      expect(p.wm_fusion.frame_seq).toBe(0);
    }
  });

  test("overhead fixtures (min_z > robot height) cause zero phantom ground collision", () => {
    const mapWithHood = {
      ...BUILTIN_COMMISSARY,
      static_aabbs: [
        ...BUILTIN_COMMISSARY.static_aabbs,
        { id: "hood-kettle-12ft", min_m: [14.021, 1.842, 2.134] as [number, number, number], max_m: [15.24, 5.5, 2.744] as [number, number, number] },
      ],
    };
    const spec = ARCHETYPE_CATALOG["ackermann"]!;
    const body = {
      id: "ack-under-hood",
      x: 13.72,
      y: 2.06,
      yaw: 0,
      vxWorld: 0.6,
      vyWorld: 0,
      omegaZ: 0,
      mass: spec.mass_kg,
      inertiaZ: spec.inertia_zz_kgm2,
      halfLen: spec.hull_half_len_m,
      radius: spec.hull_half_wid_m,
      heightM: spec.height_m,
    };
    const pgs = solveFleetMulticontactPgs([body], mapWithHood.static_aabbs, mapWithHood.room_width_m, mapWithHood.room_depth_m, 1 / 60);
    expect(pgs.maxContactForce[0]).toBe(0);
    expect(body.x).toBe(13.72);
    expect(body.y).toBe(2.06);
  });

  test("optimus physics card matches optimusCard exactly and has physical hull bounds", () => {
    const spec = ARCHETYPE_CATALOG["optimus"];
    expect(spec).toBeDefined();
    expect(spec!.mass_kg).toBe(optimusCard.massKg);
    expect(spec!.inertia_zz_kgm2).toBeCloseTo(optimusCard.inertiaYaw, 10);
    expect(spec!.com_height_m).toBeCloseTo(optimusCard.centreOfMassM[1], 10);
    expect(spec!.height_m).toBeCloseTo(optimusCard.heightM, 10);
    expect(spec!.nominal_speed_mps).toBe(optimusCard.nominalSpeed);
    expect(spec!.max_speed_mps).toBe(optimusCard.maxSpeed);
    expect(spec!.hull_half_len_m).toBeGreaterThan(0.18);
    expect(spec!.hull_half_len_m).toBeLessThan(0.6);
    expect(spec!.hull_half_wid_m).toBeGreaterThan(0.18);
    expect(spec!.hull_half_wid_m).toBeLessThan(0.6);
  });

  test("g1 physics card matches g1Card URDF sum exactly and is selectable across 20 archetypes", () => {
    const spec = ARCHETYPE_CATALOG.g1;
    expect(spec).toBeDefined();
    expect(spec!.mass_kg).toBeCloseTo(g1Card.massKg, 10);
    expect(spec!.inertia_zz_kgm2).toBeCloseTo(g1Card.inertiaYaw, 10);
    expect(spec!.com_height_m).toBeCloseTo(g1Card.centreOfMassM[1], 10);
    expect(spec!.height_m).toBeCloseTo(g1Card.heightM, 10);
    expect(spec!.nominal_speed_mps).toBeCloseTo(g1Card.nominalSpeed, 10);
    expect(spec!.max_speed_mps).toBe(g1Card.maxSpeed);
  });

  test("full-length snake-crawler CAD hull enforces wall & perpendicular non-penetration", () => {
    const spec = ARCHETYPE_CATALOG["snake-crawler"]!;
    expect(spec.hull_half_len_m).toBeGreaterThan(0.8);
    // Perpendicular snake collision across middle section (both bodies 0.94m halfLen, crossing at center)
    const snakeA = {
      id: "snakeA",
      x: 8.0,
      y: 8.0,
      yaw: 0,
      vxWorld: 0.6,
      vyWorld: 0,
      omegaZ: 0,
      mass: spec.mass_kg,
      inertiaZ: spec.inertia_zz_kgm2,
      halfLen: spec.hull_half_len_m,
      radius: spec.hull_half_wid_m,
      heightM: spec.height_m,
    };
    const snakeB = {
      id: "snakeB",
      x: 8.9,
      y: 8.0,
      yaw: Math.PI / 2,
      vxWorld: -0.6,
      vyWorld: 0,
      omegaZ: 0,
      mass: spec.mass_kg,
      inertiaZ: spec.inertia_zz_kgm2,
      halfLen: spec.hull_half_len_m,
      radius: spec.hull_half_wid_m,
      heightM: spec.height_m,
    };
    const res = solveFleetMulticontactPgs([snakeA, snakeB], [], 15, 19, 1 / 60);
    expect(res.maxContactForce[0]!).toBeGreaterThan(1);
    expect(res.maxContactForce[1]!).toBeGreaterThan(1);
  });

  test("nonlinear multi-circle separation does not overshoot N*pen on parallel hulls or push interior overlaps deeper", () => {
    // 1. Parallel wall grazing on multi-circle archetypes (optimus 3, quad-arm 6, snake-crawler 9 circles):
    for (const id of ["optimus", "quad-arm", "snake-crawler"] as const) {
      const spec = ARCHETYPE_CATALOG[id]!;
      const r = spec.hull_half_wid_m;
      const body = {
        id,
        x: 0.05 + r - 0.02, // 2 cm penetration into west wall x = 0.05
        y: 8.0,
        yaw: Math.PI / 2,
        vxWorld: 0,
        vyWorld: 0,
        omegaZ: 0,
        mass: spec.mass_kg,
        inertiaZ: spec.inertia_zz_kgm2,
        halfLen: spec.hull_half_len_m,
        radius: r,
        heightM: spec.height_m,
      };
      solveFleetMulticontactPgs([body], [], 15, 19, 1 / 60);
      expect(body.x).toBeCloseTo(0.05 + r, 3);
    }

    // 2. Parallel peer-to-peer contact (two elongated bodies, 2 cm overlap): exact 0.50 m separation, no 5x overshoot.
    const peerA = {
      id: "peerA", x: 5.0, y: 8.0, yaw: Math.PI / 2,
      vxWorld: 0, vyWorld: 0, omegaZ: 0, mass: 50, inertiaZ: 3.0, halfLen: 0.7, radius: 0.25,
    };
    const peerB = {
      id: "peerB", x: 5.48, y: 8.0, yaw: Math.PI / 2,
      vxWorld: 0, vyWorld: 0, omegaZ: 0, mass: 50, inertiaZ: 3.0, halfLen: 0.7, radius: 0.25,
    };
    solveFleetMulticontactPgs([peerA, peerB], [], 15, 19, 1 / 60);
    expect(peerB.x - peerA.x).toBeCloseTo(0.5, 3);

    // 3. Interior obstacle overlap near east wall: must escape west toward x = 13.20, never push east into wall/obstacle.
    const trapped = {
      id: "trapped", x: 13.6, y: 8.0, yaw: 0,
      vxWorld: 0, vyWorld: 0, omegaZ: 0, mass: 50, inertiaZ: 3.0, halfLen: 0.0, radius: 0.3, heightM: 1.5,
    };
    const eastObs = { id: "east-counter", min_m: [13.5, 6.0, 0] as [number, number, number], max_m: [14.9, 10.0, 1.2] as [number, number, number] };
    solveFleetMulticontactPgs([trapped], [eastObs], 15, 19, 1 / 60);
    expect(trapped.x).toBeLessThanOrEqual(13.201);
  });

  test("legged gait clock stays locked 1:1 with true ground velocity (no dry foot skating)", () => {
    const fleet = new CommissaryFleetController();
    fleet.setRobotArchetype("ackermann-tug-01", "humanoid");
    const wm = {
      collision_risk: 0.04,
      steering_rad: 0,
      accel_mps2: 0.1,
      speed_mps: 0.85,
      source: "baseline",
      frame_seq: 1,
      latency_ms: 1.0,
    };
    let prevClock = 0;
    let clockSum = 0;
    let distSum = 0;
    const spec = ARCHETYPE_CATALOG["humanoid"]!;
    for (let k = 0; k < 60; k++) {
      const s = fleet.step(1 / 30, wm);
      const hum = s.robots[0]!;
      const dClock = hum.joints.mech_clock_s - prevClock;
      prevClock = hum.joints.mech_clock_s;
      if (k > 20) {
        clockSum += dClock * spec.nominal_speed_mps;
        distSum += hum.velocity.speed_mps * (1 / 30);
      }
    }
    const skateRatio = clockSum / Math.max(0.05, distSum);
    expect(skateRatio).toBeGreaterThan(0.92);
    expect(skateRatio).toBeLessThan(1.12);
  });

  test("Rust WASM engine initializes cleanly when /kitchen/pkg/ is present", async () => {
    await initKitchenWasm();
    if (!isKitchenWasmReady()) return;
    const fleet = new CommissaryFleetController();
    const wm = new FpvWorldModel();
    const rgba = new Uint8Array(64 * 64 * 4).fill(110);
    const pred = wm.infer(rgba, 64, 64, 1, 4, 0.9, DRY_FLOOR_MU, 0.65, 0.52);
    expect(pred.model_source).toBe("badas-rust-wasm-hyper-kernel");
    expect(pred.candidate_trajectories.length).toBe(6);

    const snap = fleet.step(1 / 30, {
      collision_risk: pred.collision_risk,
      steering_rad: pred.steering_rad,
      accel_mps2: pred.accel_mps2,
      speed_mps: pred.speed_mps,
      source: pred.model_source,
      frame_seq: pred.frame_seq,
      latency_ms: pred.latency_ms,
    });
    expect(snap.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    expect(snap.robots[0]!.mechanics.contact.fl_load_n).toBeGreaterThan(10);
  });
});
