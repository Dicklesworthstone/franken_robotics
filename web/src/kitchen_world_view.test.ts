import { expect, test } from "bun:test";
import { sampleFromWorld, type SafetySample } from "./kitchen/safety_labels";
import { physicsHref, sampleEvents, tally, useWorldPhysics, worldViewFloorBoxes } from "./kitchen/world_view";
import type { WorldRobotReading } from "./kitchen/world_fleet";

test("the physics switch keeps the page's address and only turns world physics on or off", () => {
  const on = physicsHref("https://frankenrobotics.com/kitchen/?meal=minestrone&robot=g1", true);
  expect(new URL(on).searchParams.get("physics")).toBe("world");
  expect(new URL(on).searchParams.get("meal")).toBe("minestrone");
  expect(new URL(on).searchParams.get("robot")).toBe("g1");
  const off = physicsHref(on, false);
  expect(new URL(off).searchParams.get("physics")).toBe("planar");
  expect(useWorldPhysics(new URLSearchParams())).toBe(true);
  expect(useWorldPhysics(new URL(off).searchParams)).toBe(false);
  expect(new URL(off).searchParams.get("meal")).toBe("minestrone");
});

function sample(over: Partial<SafetySample>): SafetySample {
  return { t: 0, x: 0, y: 0, yaw: 0, vx: 0, vy: 0, wz: 0, clearance_m: 1, nearest: null, ttc_s: null, ttc_with: null,
    ttc_speed_mps: null, contact_n: 0, contact_peak_n: 0, contact_with: null, contact_link: null, contact_impulse_ns: 0,
    substep_s: 0.004, ...over };
}

test("switching physics restarts the active crew, menu and inventory, even when the original URL names another shift", () => {
  const shift = {mode: "human", menu: "soup-and-broccoli", startAt: "pass"} as const;
  const off = new URL(physicsHref("https://example.test/kitchen/?physics=world&crew=hybrid&menu=minestrone&renderer=webgpu#vision", false, shift));
  expect(Object.fromEntries(off.searchParams)).toEqual({physics: "planar", crew: "human", menu: "soup-and-broccoli", renderer: "webgpu", opening: "pass"});
  expect(off.hash).toBe("#vision");
  const restored = new URL(physicsHref(off.href, true, shift));
  expect(restored.searchParams.get("physics")).toBe("world");
  expect(restored.searchParams.get("opening")).toBe("pass");
  const patrol = new URL(physicsHref("https://example.test/kitchen/?scenario=patrol", true, null));
  expect([...patrol.searchParams.keys()]).toEqual(["scenario", "physics"]);
});

test("a contact and a close call each count once, when they begin; its own links and slow closing do not", () => {
  // A contact is the tick's strongest pair force (`contact_peak_n`), whatever is left at its last substep.
  const hit = sample({ contact_peak_n: 60, contact_with: "static", contact_link: "hind.left.thigh" });
  const close = sample({ ttc_s: 0.3, ttc_with: "g1-01", ttc_speed_mps: 0.3 });
  expect(sampleEvents(hit)).toEqual({ contact: true, close: false });
  expect(sampleEvents(close)).toEqual({ contact: false, close: true });
  expect(sampleEvents(sample({ contact_peak_n: 200, contact_with: "self" })).contact).toBe(false);
  expect(sampleEvents(sample({ contact_peak_n: 10, contact_with: "static" })).contact).toBe(false);
  expect(sampleEvents(sample({ ttc_s: 0.3, ttc_speed_mps: 0.05 })).close).toBe(false);
  expect(sampleEvents(sample({ ttc_s: 0, ttc_speed_mps: 0.3 })).close).toBe(false);
  // Held for three ticks, then again after a clear tick: two contacts; one close call.
  let t = tally(undefined, hit);
  t = tally(t, hit);
  t = tally(t, { ...hit, ...close });
  t = tally(t, sample({}));
  t = tally(t, hit);
  expect(t.contacts).toBe(2);
  expect(t.close).toBe(1);
});

test("a clear redraw retains strikes between frames and a held contact never counts twice", () => {
  const history = { contacts: 3, ticks: 9, touching: false, peakN: 80, impulseNs: .42 };
  const clear = tally(undefined, sample({}), history);
  expect(clear.contacts).toBe(3);
  const hit = sample({ contact_peak_n: 20, contact_with: "static" });
  const current = { ...history, contacts: 4, ticks: 10, touching: true };
  const first = tally(clear, hit, current);
  expect(tally(first, hit, current)).toEqual(first);
  expect(first.contacts).toBe(4);
  expect(tally(first, sample({}), { ...history, contacts: 0, ticks: 1 }).contacts).toBe(0);
});

test("worldViewFloorBoxes includes all four perimeter room walls for TTC and clearance", () => {
  const boxes = worldViewFloorBoxes({
    activeObstacles: () => [],
    movingFixtures: undefined,
    map: { room_width_m: 16, room_depth_m: 20 } as never,
  });
  expect(boxes.map((b) => b.id)).toEqual(["wall-south", "wall-north", "wall-west", "wall-east"]);
  const readings = new Map<string, WorldRobotReading>([[
    "g1-01",
    {
      station: [15.1, 10],
      yaw: 0,
      vxBody: 0.5,
      vyBody: 0,
      yawRate: 0,
      fallen: false,
      bumper: { forceN: 0, peakN: 0, with: "none", link: "", impulseNs: 0, substepS: 0.004, sinceSpawn: { contacts: 0, ticks: 1, touching: false, peakN: 0, impulseNs: 0 } },
    } as unknown as WorldRobotReading,
  ]]);
  const s = sampleFromWorld(1, "g1-01", readings, () => 0.3, boxes);
  expect(s.ttc_with).toBe("wall-east");
  expect(s.ttc_s).toBeCloseTo((16 - 15.1 - 0.3) / 0.5, 6);
  expect(s.clearance_m).toBeCloseTo(0.6, 6);
});
