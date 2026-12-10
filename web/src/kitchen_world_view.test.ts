import { expect, test } from "bun:test";
import type { SafetySample } from "./kitchen/safety_labels";
import { physicsHref, sampleEvents, tally } from "./kitchen/world_view";

test("the physics switch keeps the page's address and only turns world physics on or off", () => {
  const on = physicsHref("https://frankenrobotics.com/kitchen/?meal=minestrone&robot=g1", true);
  expect(new URL(on).searchParams.get("physics")).toBe("world");
  expect(new URL(on).searchParams.get("meal")).toBe("minestrone");
  expect(new URL(on).searchParams.get("robot")).toBe("g1");
  const off = physicsHref(on, false);
  expect(new URL(off).searchParams.has("physics")).toBe(false);
  expect(new URL(off).searchParams.get("meal")).toBe("minestrone");
});

function sample(over: Partial<SafetySample>): SafetySample {
  return { t: 0, x: 0, y: 0, yaw: 0, vx: 0, vy: 0, wz: 0, clearance_m: 1, nearest: null, ttc_s: null, ttc_with: null,
    ttc_speed_mps: null, contact_n: 0, contact_with: null, contact_link: null, ...over };
}

test("a contact and a close call each count once, when they begin; its own links and slow closing do not", () => {
  const hit = sample({ contact_n: 60, contact_with: "static", contact_link: "hind.left.thigh" });
  const close = sample({ ttc_s: 0.3, ttc_with: "g1-01", ttc_speed_mps: 0.3 });
  expect(sampleEvents(hit)).toEqual({ contact: true, close: false });
  expect(sampleEvents(close)).toEqual({ contact: false, close: true });
  expect(sampleEvents(sample({ contact_n: 200, contact_with: "self" })).contact).toBe(false);
  expect(sampleEvents(sample({ contact_n: 10, contact_with: "static" })).contact).toBe(false);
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
