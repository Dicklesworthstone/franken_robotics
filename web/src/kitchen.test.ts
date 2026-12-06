import { describe, expect, test } from "bun:test";
import { CommissaryFleetController, CAYLEY_BOUND_SQUARED, integrateCayleyBounded, quatFromRpy } from "./kitchen/lie_fleet";
import { FpvWorldModel } from "./kitchen/badas_edge";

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
      expect(robot.lie_control.power_w).toBeGreaterThanOrEqual(0);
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
    expect(p2.model_source).toBe("badas-fpv-edge");
  });
});
