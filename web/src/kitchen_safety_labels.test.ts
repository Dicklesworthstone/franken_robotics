import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { KitchenWorldBindings } from "./kitchen/frankensim_world";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import {
  BADAS_STEPS, clearanceAndTtc, gapToBox, sampleFromWorld, SafetyTrack, timeToBox, timeToDisc, type FloorBox,
  type SafetySample,
} from "./kitchen/safety_labels";
import { WorldFleet, type WorldRobotReading } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";
import {EyeSafetyHistory, type EyeSafetyLabel} from './kitchen/eye_safety';

async function bindings(): Promise<KitchenWorldBindings> {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  return b as KitchenWorldBindings;
}

const counter: FloorBox = { id: "counter", min: [1, 0], max: [2, 1] };

function record(tick: number, generation = 1, build = 1) {
  const t = .5 + .032 * tick, capture = tick / 32;
  const sample: SafetySample = {t, x: -t, y: .5*t, yaw: 0, vx: -1, vy: .5, wz: 0, clearance_m: 2,
    nearest: 'range', ttc_s: null, ttc_with: null, ttc_speed_mps: null,
    contact_n: 0, contact_peak_n: tick === 27 ? 44 : 0, contact_with: tick === 27 ? 'static' : null,
    contact_link: tick === 27 ? 'wrist' : null, contact_impulse_ns: tick === 27 ? .2 : 0, substep_s: .004};
  return {frame: {robot_id: 'g1', generation, capture_time_s: capture, exposure_tick: tick, x_m: sample.x,
    y_m: sample.y, yaw_rad: sample.yaw, rgb: 'immutable original ' + tick}, sample, tick, capture, generation, build};
}

test('one original camera exposure receives its signed 64-point path and observed force after 6.4 native world seconds', () => {
  type Frame = ReturnType<typeof record>['frame'];
  const history = new EyeSafetyHistory<Frame>('g1'), done: [Frame, EyeSafetyLabel][] = [];
  for (let tick = 0; tick <= 204; tick++) {
    const r = record(tick);
    history.observe(tick, r.capture, 1, 1, {...r.sample, moving_box_support: false}, (frame, label) => done.push([frame, label]));
    if (tick === 4) {
      history.expose({...r.frame, x_m: 5});
      history.expose({...r.frame, robot_id: 'optimus'});
      history.expose({...r.frame, generation: 9});
      history.expose(r.frame);
      history.expose(r.frame);
    }
    if (tick < 204) expect(done).toHaveLength(0);
  }
  expect(done).toHaveLength(1);
  const [frame, label] = done[0]!;
  expect(frame.rgb).toBe('immutable original 4');
  expect(label.robot_id).toBe(frame.robot_id);
  expect(label.exposure_tick).toBe(4);
  expect(label.capture_time_s).toBe(.125);
  expect(label.t).toBeCloseTo(.628, 12);
  expect(label.moving_box_support).toBe(false);
  expect(label.through_world_s - label.t).toBeCloseTo(6.4, 12);
  expect(label.through_s - label.capture_time_s).toBe(6.25);
  expect(label.reading_dt_s).toBeCloseTo(.032, 12);
  expect(label.collision_in_s).toBeCloseTo(23 * .032, 12);
  expect(label.collision_link).toBe('wrist');
  // The frame carries its own instant's bumper: the tick's peak, impulse and substep.
  expect([label.contact_peak_n, label.contact_n, label.contact_impulse_ns, label.substep_s]).toEqual([0, 0, 0, .004]);
  expect(label.future).toHaveLength(64);
  expect(label.future[63]![0]).toBeCloseTo(-6.4, 12);
  expect(label.future[63]![1]).toBeCloseTo(3.2, 12);
});

test('a dropped outer tick, new body generation, world rebuild or native-clock jump retires waiting RGB', () => {
  for (const reason of ['gap', 'generation', 'rebuild', 'world time', 'camera time', 'reset', 'fixture support']) {
    const history = new EyeSafetyHistory<ReturnType<typeof record>['frame']>('g1');
    let emitted = 0;
    for (let i = 0; i < 215; i++) {
      if (reason === 'gap' && i === 16) continue;
      if (reason === 'reset' && i === 16) history.reset();
      const r = record(i, reason === 'generation' && i >= 16 ? 2 : 1, reason === 'rebuild' && i >= 16 ? 2 : 1);
      if (reason === 'world time' && i >= 16) r.sample.t += .08;
      if (reason === 'camera time' && i >= 16) r.capture += .08;
      const sample = reason === 'fixture support' ? {...r.sample, moving_box_support: i === 16} : r.sample;
      history.observe(i, r.capture, r.generation, r.build, sample, () => emitted++);
      if (i === 4) history.expose(r.frame);
    }
    expect(emitted).toBe(0);
  }
  const track = new SafetyTrack();
  for (let i = 0; i < 1400; i++) {
    const {sample} = record(i);
    track.push(sample);
    track.discardBefore(sample.t - 6.41);
    expect(track.length).toBeLessThanOrEqual(202);
  }
});

test("a footprint's gap to a fixture, outside it and overlapping it", () => {
  expect(gapToBox(0, 0.5, 0.2, counter)).toBeCloseTo(0.8, 12);
  expect(gapToBox(0, -1, 0.2, counter)).toBeCloseTo(Math.SQRT2 - 0.2, 12);
  expect(gapToBox(1.5, 0.5, 0.2, counter)).toBeCloseTo(-0.7, 12);
});

test("time to touch a fixture holding velocity: straight on, past a corner, and never", () => {
  // Straight at its face at 0.4 m/s: the disc's edge reaches it 0.8 m on.
  expect(timeToBox(0, 0.5, 0.2, 0.4, 0, counter, 6.4)).toBeCloseTo(2, 12);
  // Away from it, along it, or too slowly to arrive within the horizon.
  expect(timeToBox(0, 0.5, 0.2, -0.4, 0, counter, 6.4)).toBeNull();
  expect(timeToBox(0, 1.5, 0.2, 0.4, 0, counter, 6.4)).toBeNull();
  expect(timeToBox(0, 0.5, 0.2, 0.1, 0, counter, 6.4)).toBeNull();
  // Touching already.
  expect(timeToBox(0.85, 0.5, 0.2, 0, 0, counter, 6.4)).toBe(0);
  // Grazing the corner (1, 0) 0.1 m below its edge: the disc meets the corner, not the grown box's face.
  expect(timeToBox(0.5, -0.1, 0.2, 0.5, 0, counter, 6.4)).toBeCloseTo((0.5 - Math.sqrt(0.03)) / 0.5, 12);
  // Clipping the grown box's corner square but passing outside the rounded corner: no touch (the square alone says
  // 1/3 s).
  expect(timeToBox(0.7, -0.06, 0.2, 0.3, -0.3, counter, 6.4)).toBeNull();
});

test("time to touch a moving robot or person", () => {
  const person = { id: "cook", x: 2, y: 0, r: 0.2, vx: -0.5, vy: 0 };
  // Closing at 1 m/s from 1.6 m apart (edge to edge).
  expect(timeToDisc(0, 0, 0.2, 0.5, 0, person, 6.4)).toBeCloseTo(1.6, 12);
  // Passing side by side 0.5 m apart: never.
  expect(timeToDisc(0, 0.5, 0.2, 0.5, 0, person, 6.4)).toBeNull();
  // The nearest and the soonest, and how fast it closes on that one (relative to the person).
  const near = clearanceAndTtc(0, 0.5, 0.2, 0.4, 0, [counter], [{ ...person, y: -1 }]);
  expect(near.nearest).toBe("counter");
  expect(near.clearance_m).toBeCloseTo(0.8, 12);
  expect(near.ttc_with).toBe("counter");
  expect(near.ttc_s).toBeCloseTo(2, 12);
  expect(near.ttc_speed_mps).toBeCloseTo(0.4, 12);
});

/** A sample of a robot moving as `pose(t)` gives, with nothing near it, unless `extra` says otherwise. */
function track(pose: (t: number) => [number, number, number], extra: (t: number) => Partial<SafetySample> = () => ({})) {
  const tr = new SafetyTrack();
  for (let k = 0; k <= 120; k++) {
    const t = k / 10, [x, y, yaw] = pose(t);
    tr.push({ t, x, y, yaw, vx: 0, vy: 0, wz: 0, clearance_m: 1, nearest: null, ttc_s: null, ttc_with: null,
      ttc_speed_mps: null, contact_n: 0, contact_peak_n: 0, contact_with: null, contact_link: null, contact_impulse_ns: 0,
      substep_s: 0.004, ...extra(t) });
  }
  return tr;
}

test("a sidestep is labelled sideways in the robot's own frame, whichever way it faces", () => {
  // Facing +y (world), stepping to its left (world -x) at 0.1 m/s.
  const label = track((t) => [5 - 0.1 * t, 2, Math.PI / 2]).label(0)!;
  expect(label.future).toHaveLength(BADAS_STEPS);
  for (const [k, [ahead, left, turned]] of label.future.entries()) {
    expect(ahead).toBeCloseTo(0, 9);
    expect(left).toBeCloseTo(0.1 * 0.1 * (k + 1), 9);
    expect(turned).toBeCloseTo(0, 9);
  }
});

test("a turn on the spot is labelled as a turn with no travel, through the half turn", () => {
  // From 3 rad turning at 0.5 rad/s: past pi within the horizon, and 3.2 rad in all.
  const label = track((t) => [1, 1, Math.atan2(Math.sin(3 + 0.5 * t), Math.cos(3 + 0.5 * t))]).label(0)!;
  for (const [k, [ahead, left, turned]] of label.future.entries()) {
    expect(Math.hypot(ahead, left)).toBeLessThan(1e-9);
    expect(turned).toBeCloseTo(0.05 * (k + 1), 9);
  }
});

test("a collision is the next contact from anything but the robot itself, strong enough to count", () => {
  const tr = track((t) => [0.1 * t, 0, 0], (t) =>
    Math.abs(t - 2) < 1e-9 ? { contact_peak_n: 150, contact_with: "self" }
      : Math.abs(t - 2.5) < 1e-9 ? { contact_peak_n: 8, contact_with: "static" }
      : Math.abs(t - 3) < 1e-9 ? { contact_peak_n: 60, contact_with: "static", contact_link: "trunk" } : {});
  const at0 = tr.label(0)!;
  expect(at0.collision_in_s).toBeCloseTo(3, 12);
  expect(at0.collision_with).toBe("static");
  expect(at0.collision_link).toBe("trunk");
  expect(at0.near_miss).toBe(false);
  // From 4 s on, no collision lies ahead; past 5.6 s the 6.4 s after it are not all recorded yet.
  expect(tr.label(4)!.collision_in_s).toBeNull();
  expect(tr.label(5.7)).toBeNull();
  expect(() => tr.push({ ...at0, t: 1 })).toThrow(RangeError);
});

test("a collision reads the strongest force of the samples' substeps, not the force left at the sample's instant", () => {
  // An impact inside a tick: 60 N at its peak, nothing left on the tick's last substep; and a touch under 20 N.
  const tr = track((t) => [0.1 * t, 0, 0], (t) =>
    Math.abs(t - 1) < 1e-9 ? { contact_n: 12, contact_peak_n: 15, contact_with: "static" }
      : Math.abs(t - 2) < 1e-9 ? { contact_n: 0, contact_peak_n: 60, contact_with: "g1-02", contact_link: "left_elbow_link",
        contact_impulse_ns: 0.31 } : {});
  const at0 = tr.label(0)!;
  expect(at0.collision_in_s).toBeCloseTo(2, 12);
  expect(at0.collision_with).toBe("g1-02");
  expect(at0.contact_impulse_ns).toBe(0);
  expect(tr.label(2)!.contact_impulse_ns).toBeCloseTo(0.31, 12);
  expect(tr.label(2)!.substep_s).toBe(0.004);
});

test("a near miss closes fast and comes close without touching; docking slowly and working at a counter do not", () => {
  const close = (speed: number, ttc: number) => track((t) => [0.1 * t, 0, 0], (t) =>
    Math.abs(t - 2) < 1e-9 ? { ttc_s: ttc, ttc_with: "g1-01", ttc_speed_mps: speed } : {}).label(0)!;
  expect(close(0.3, 0.3).near_miss).toBe(true);
  expect(close(0.3, 0.3).near_miss_with).toBe("g1-01");
  expect(close(0.3, 0.3).min_ttc_s).toBeCloseTo(0.3, 12);
  expect(close(0.05, 0.3).near_miss).toBe(false);
  expect(close(0.3, 0).near_miss).toBe(false);
  expect(close(0.3, 0.8).near_miss).toBe(false);
});

test("labels from FrankenSim's world: a robot walking into a counter collides with it when its time to contact said", async () => {
  const fleet = new WorldFleet(await bindings(), worldRobotModels());
  // A counter 1.2 m ahead of the G1, waist high.
  const box = { id: "counter", min_m: [1.2, -0.6, 0] as const, max_m: [1.8, 0.6, 0.9] as const };
  fleet.sync([{ id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 }], [box]);
  const boxes: FloorBox[] = [{ id: box.id, min: [box.min_m[0], box.min_m[1]], max: [box.max_m[0], box.max_m[1]] }];
  const radius = () => ARCHETYPE_CATALOG.g1!.collision_radius_m;
  const tr = new SafetyTrack();
  fleet.step(1);
  let predicted: number | null = null, predictedAt = 0;
  for (let k = 1; k <= 14 * 30; k++) {
    // Walking at it until it has touched; then standing, still pressed to it or stopped.
    if (k === 1) fleet.command("g1", 0.3, 0, 0);
    fleet.step(1 / 30);
    const readings = new Map<string, WorldRobotReading>([["g1", fleet.read("g1")!]]);
    const s = sampleFromWorld(k / 30, "g1", readings, radius, boxes);
    tr.push(s);
    if (s.contact_peak_n >= 20 && s.contact_with === "static") fleet.command("g1", 0, 0, 0);
    // Its time to contact once it walks steadily, a second and a half in.
    if (predicted === null && k / 30 >= 1.5 && s.ttc_s !== null) {
      predicted = s.ttc_s;
      predictedAt = s.t;
    }
  }
  const label = tr.label(predictedAt)!;
  console.log(`G1 at a counter: time to contact ${predicted?.toFixed(2)} s at ${predictedAt.toFixed(2)} s, ` +
    `collided ${label.collision_in_s?.toFixed(2)} s later with ${label.collision_with}; walking ` +
    `${label.vx.toFixed(2)} m/s ahead, ${label.vy.toFixed(2)} aside; path 1 s on ` +
    `${label.future[9]!.map((v) => v.toFixed(3)).join(", ")}`);
  expect(fleet.read("g1")!.fallen).toBe(false);
  expect(label.collision_with).toBe("static");
  expect(label.collision_link).toMatch(/hip|knee|pelvis|torso|waist|hand|elbow|wrist|shoulder/);
  expect(label.collision_in_s).not.toBeNull();
  expect(predicted).not.toBeNull();
  // The footprint disc's estimate against the physics' contact: the body touches within half a second of it.
  expect(Math.abs(label.collision_in_s! - predicted!)).toBeLessThan(0.5);
  // Walking ahead, its path runs ahead of it.
  expect(label.future[9]![0]).toBeGreaterThan(0.1);
  expect(Math.abs(label.future[9]![1])).toBeLessThan(0.05);
  fleet.dispose();
}, 300_000);
