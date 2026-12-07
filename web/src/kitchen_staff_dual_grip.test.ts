import { expect, test } from "bun:test";
import { KitchenStaffCrew, parseStaffManifest, type Vec3, worldToCookLocal } from "./kitchen/kitchen_staff";

const url = new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url);
const manifest = parseStaffManifest(await Bun.file(url).json());
const distance = (a: Vec3, b: Vec3) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
const point = ([x, y, z]: Vec3) => ({ x, y, z });

test("a line cook keeps both flanges level while lifting and turning a loaded hotel", () => {
  const crew = new KitchenStaffCrew(manifest);
  const command = {
    staff_id: "line", preset: "p95", activity: "prep", gesture: "touch", carry_hand: "both",
    goal: {x: 0, y: 0, yaw: 0}, load: {id: "soup-pan", mass_kg: 5.8, size_m: [.325, .265, .10] as Vec3},
  } as const;
  const left: Vec3 = [.45, .14, 1.08], right: Vec3 = [.33, -.14, 1.08];
  crew.dispatch({...command, seq: 1, work_point: point(right), left_work_point: point(left)});
  for (let i = 0; i < 120; i++) crew.step(1 / 60);
  // Swing about the right flange in the horizontal plane while raising both by 14 cm.
  // The left hand has farther to travel. Both points lie on the same rigid pan.
  const yaw = -.55, dx = left[0] - right[0], dy = left[1] - right[1];
  const nextR: Vec3 = [right[0], right[1] + .025, right[2] + .14];
  const nextL: Vec3 = [nextR[0] + dx * Math.cos(yaw) - dy * Math.sin(yaw),
    nextR[1] + dx * Math.sin(yaw) + dy * Math.cos(yaw), nextR[2]];
  crew.dispatch({...command, seq: 2, preserve_work_grip: true, work_point: point(nextR), left_work_point: point(nextL)});
  let peak = 0, spanError = 0;
  const span = Math.hypot(dx, dy);
  for (let i = 0; i < 120; i++) {
    const {sockets} = crew.step(1 / 60)[0]!;
    peak = Math.max(peak, Math.abs(sockets.grip_L[2] - sockets.pinch_grip_R[2]));
    spanError = Math.max(spanError, Math.abs(distance(sockets.grip_L, sockets.pinch_grip_R) - span));
  }
  const end = crew.frames()[0]!.sockets;
  expect(distance(end.pinch_grip_R, nextR)).toBeLessThan(.012);
  expect(distance(end.grip_L, nextL)).toBeLessThan(.012);
  expect(peak).toBeLessThan(span * Math.sin(Math.PI / 180));
  expect(spanError).toBeLessThan(.004);
});

for (const preset of ["p50", "p95"] as const) {
  test(preset + " holds two independent kettle handles during a sidestep and engages the new height", () => {
    const crew = new KitchenStaffCrew(manifest),
      left: Vec3 = [.44, .16, 1.23],
      right: Vec3 = [.44, -.18, 1.14];
    const command = {
      staff_id: "cook",
      seq: 1,
      preset,
      goal: { x: 0, y: 0, yaw: 0 },
      activity: "prep",
      gesture: "touch",
      carry_hand: "both",
      work_point: point(right),
      left_work_point: point(left),
      load: { id: "stockpot-soup", mass_kg: 5.6, size_m: [.38, .31, .37], center_m: [.4, 0, 1.12] },
    } as const;
    crew.dispatch({
      ...command,
      load: { ...command.load, size_m: [.38, .31, .37], center_m: [.4, 0, 1.12] },
    });
    for (let i = 0; i < 120; i++) crew.step(1 / 60);
    const stable = crew.frames()[0]!;
    expect(distance(stable.sockets.grip_L, left)).toBeLessThan(.012);
    expect(distance(stable.sockets.pinch_grip_R, right)).toBeLessThan(.012);
    const l0 = worldToCookLocal(stable.root, stable.sockets.grip_L),
      r0 = worldToCookLocal(stable.root, stable.sockets.pinch_grip_R);
    const nextL: Vec3 = [.38, .36, 1.35], nextR: Vec3 = [.38, .06, 1.09];
    crew.dispatch({
      ...command,
      seq: 2,
      goal: { x: 0, y: .20, yaw: 0 },
      walk_facing_rad: 0,
      preserve_work_grip: true,
      left_work_point: point(nextL),
      work_point: point(nextR),
      load: { ...command.load, size_m: [.38, .31, .37], center_m: [.4, .1, 1.12] },
    });
    let walking = 0, largest = 0;
    for (let i = 0; i < 300; i++) {
      const frame = crew.step(1 / 60)[0]!;
      if (frame.phase === "walking" && frame.root.y > .02 && frame.root.y < .16) {
        walking++;
        largest = Math.max(
          largest,
          distance(l0, worldToCookLocal(frame.root, frame.sockets.grip_L)),
          distance(r0, worldToCookLocal(frame.root, frame.sockets.pinch_grip_R)),
        );
      }
    }
    expect(walking).toBeGreaterThan(4);
    expect(largest).toBeLessThan(.035);
    const at = crew.frames()[0]!;
    expect(distance(at.sockets.grip_L, nextL)).toBeLessThan(.012);
    expect(distance(at.sockets.pinch_grip_R, nextR)).toBeLessThan(.012);
    expect(at.hand_sockets).toEqual({ left: "grip_L", right: "pinch_grip_R" });
  });
}
