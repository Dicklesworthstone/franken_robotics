import { expect, test } from "bun:test";
import {
  DelayedWorldPhysics, fallSigns, fallSignsNote, outsideScalers, packetSafetySample, progressKey, SafetyTally, ShiftDigest,
  WorldShiftRecorder, type LegSample, type PacketRobot, type RecordedWorld,
} from "./shift_record";
import recordedFall from "./testdata/recorded-armdog-fall.json";
import type { ContactPoint } from "./spatial_contacts";
import { addJointTorques, type WorldDiagnostics, type WorldPhysics, type WorldRobotReading } from "./world_fleet";

test("a joint keeps the first overloaded job and the first tick of the highest peak across job changes", () => {
  const totals: NonNullable<WorldRobotReading["torque"]> = {};
  function step(tick: number, job: string | null, peakNm: number, overS: number) {
    const sample = { effortNm: 48, peakNm, lastNm: 0, peakRatio: peakNm / 48, overS, energyJ: 1, peakPowerW: 25 };
    addJointTorques(totals, "quad-arm", new Map([["hind.left.thigh", sample]]),
      { tick, job, phase: job ? "deliver" : null });
    return totals["hind.left.thigh"]!;
  }
  expect(step(0, null, 0, 0).peakAt).toEqual({ tick: 0, job: null, phase: null });
  expect(step(1, null, 48, 0).firstOver).toBeUndefined();
  step(2, "base", 49, .004);
  step(3, "dry", 54, .008);
  step(4, null, 54, .004);
  const last = step(5, "wash", 3, 0);
  expect(last.firstOver).toEqual({ tick: 2, job: "base", phase: "deliver" });
  expect(last.peakAt).toEqual({ tick: 3, job: "dry", phase: "deliver" });
  expect(last.peakNm).toBe(54);
  expect(last.overS).toBeCloseTo(.016, 12);
  expect(last.energyJ).toBe(6);
});

function reading(z: number, opts: Partial<WorldRobotReading> = {}): WorldRobotReading {
  return {
    t: [1, 2, z], q: [0, 0, 0, 1], yaw: 0, roll: 0, pitch: 0, heave: 0, vxBody: 0, vyBody: 0, yawRate: 0,
    rollRate: 0, pitchRate: 0, angles: { "left.knee": z }, station: [1, 2],
    controller: { com: [0, 0, 0], comVel: [0, 0, 0], dcm: [0, 0], dcmRef: [0, 0], vrp: [0, 0], standing: true,
      stepsTaken: 0, qpFailures: 0, feet: [], station: [1, 2] },
    fallen: false, bumper: { forceN: 0, point: null, link: null, with: null, lastN: 0, impulseNs: 0, substepS: 0.004,
      sinceSpawn: { ticks: 0, contacts: 0, peakN: 0, impulseNs: 0, touching: false } }, ...opts,
  };
}

/** A world whose one robot's base height is its step count, so a reading names the step it was taken after. */
class CountingWorld implements WorldPhysics {
  builds = 1;
  lastStepMs = 0;
  steps = 0;
  present = true;
  has(id: string) { return this.present && id === "g1-01"; }
  retire(id: string) { if (this.has(id)) this.present = false; }
  figureJoints() { return []; }
  sync() {}
  command() {}
  posture() {}
  payload() {}
  stance() {}
  step() { this.steps++; }
  room() { return Infinity; }
  read(id: string) { return this.has(id) ? reading(this.steps) : null; }
  reset() { this.steps = 0; }
  dispose() {}
}

test("the digest separates kinds, signs and order, and repeats exactly", () => {
  const run = (feed: (d: ShiftDigest) => void) => { const d = new ShiftDigest(); feed(d); return d.hex(); };
  const base = run((d) => { d.num(1); d.text("a"); d.value(null); });
  expect(base).toMatch(/^[0-9a-f]{16}$/);
  expect(run((d) => { d.num(1); d.text("a"); d.value(null); })).toBe(base);
  expect(run((d) => { d.text("a"); d.num(1); d.value(null); })).not.toBe(base);
  expect(run((d) => { d.num(1); d.text("a"); d.value(undefined); })).not.toBe(base);
  expect(run((d) => d.num(0))).not.toBe(run((d) => d.num(-0)));
  expect(run((d) => d.num(1))).not.toBe(run((d) => d.text("1")));
  expect(run((d) => d.text("ab"))).not.toBe(run((d) => { d.text("a"); d.text("b"); }));
  expect(run((d) => d.num(Number.NaN))).toBe(run((d) => d.num(0 / 0)));
  expect(run((d) => d.value(true))).not.toBe(run((d) => d.value(false)));
});

test("a delayed world is read the given number of steps late, and delay 0 is the world itself", () => {
  for (const delay of [0, 1, 2, 3]) {
    const world = new CountingWorld(), late = new DelayedWorldPhysics(world, delay);
    expect(late.read("g1-01")!.t[2]).toBe(0);
    for (let k = 1; k <= 10; k++) {
      late.step(1 / 30);
      expect(world.steps).toBe(k); // Every tick is stepped: none merged or dropped.
      expect(late.read("g1-01")!.t[2]).toBe(Math.max(0, k - delay));
    }
  }
  const world = new CountingWorld(), late = new DelayedWorldPhysics(world, 2);
  late.read("g1-01");
  late.step(1 / 30);
  world.present = false;
  expect(late.read("g1-01")).toBeNull();
  late.step(1 / 30);
  world.present = true;
  // A robot back in the world after a step without it starts a fresh history: its first reading is current.
  expect(late.read("g1-01")!.t[2]).toBe(2);
  late.step(1 / 30);
  expect(late.read("g1-01")!.t[2]).toBe(2);
  late.step(1 / 30);
  late.step(1 / 30);
  expect(late.read("g1-01")!.t[2]).toBe(3);
  late.retire("g1-01");
  expect(late.read("g1-01")).toBeNull();
  world.present = true;
  expect(late.read("g1-01")?.t[2]).toBe(5);
  expect(() => new DelayedWorldPhysics(world, 1.5)).toThrow(/whole number/);
  expect(() => new DelayedWorldPhysics(world, -1)).toThrow(/whole number/);

  // Rebuilding the inner world via sync() must clear pre-rebuild history at both delay 0 and delay > 0.
  for (const delay of [0, 2]) {
    const rebuilt = new CountingWorld();
    rebuilt.sync = () => { rebuilt.builds++; rebuilt.steps = 100; };
    const delayed = new DelayedWorldPhysics(rebuilt, delay);
    expect(delayed.read("g1-01")!.t[2]).toBe(0);
    delayed.step(1 / 30);
    delayed.step(1 / 30);
    expect(delayed.read("g1-01")!.t[2]).toBe(2 - delay);
    delayed.sync([], []);
    expect(delayed.read("g1-01")!.t[2]).toBe(100);
    delayed.step(1 / 30);
    expect(delayed.read("g1-01")!.t[2]).toBe(delay === 0 ? 101 : 100);
  }
});

/** A scripted world for the recorder: readings, link poses and counters set by the test. */
class ScriptedWorld implements RecordedWorld {
  builds = 1;
  readings = new Map<string, WorldRobotReading>();
  links = new Map<string, Map<string, number[]>>();
  counters = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  has(id: string) { return this.readings.has(id); }
  read(id: string) { return this.readings.get(id) ?? null; }
  linkPoses(id: string) { return this.links.get(id) ?? new Map(); }
  diagnostics(): WorldDiagnostics { return { contacts: 0, ...this.counters }; }
}

const robots = [
  { id: "g1-01", archetype_id: "g1", mission_leg: "walk to range", payload: { mass_kg: 2 } },
  { id: "mobile-manip-01", archetype_id: "mobile-manip", mission_leg: "idle" },
];

test("every fall is recorded with its tick, job, robot and link, and a robot standing again can fall again", () => {
  const world = new ScriptedWorld(), rec = new WorldShiftRecorder(world);
  world.links.set("g1-01", new Map([["left.ankle.roll", [0, 0, 0.02]], ["torso", [0, 0, 0.18]], ["head", [0, 0, 0.3]]]));
  const job = (id: string) => (id === "g1-01" ? "soup-water" : null);
  world.readings.set("g1-01", reading(0.75));
  expect(rec.observe(0, 0, robots, job)).toEqual([]);
  world.readings.set("g1-01", reading(0.2, { fallen: true, q: [0.5, 0, 0, Math.sqrt(0.75)],
    bumper: { forceN: 140, point: [1, 2], link: "right.elbow", with: "static", lastN: 90, impulseNs: 0.5, substepS: 0.004,
      sinceSpawn: { ticks: 1, contacts: 1, peakN: 140, impulseNs: .5, touching: true } } }));
  const [fall] = rec.observe(1, 0.5, robots, job);
  expect(fall).toMatchObject({ tick: 1, t: 0.5, robot: "g1-01", archetype: "g1", job: "soup-water", leg: "walk to range",
    link: "torso", linkZ: 0.18, bumper: { forceN: 140, link: "right.elbow", with: "static" }, baseZ: 0.2, payloadKg: 2,
    recoveredTick: null });
  expect(fall!.tiltDeg).toBeCloseTo(60, 6);
  expect(fall!.before.map((s) => s.tick)).toEqual([0, 1]);
  expect(rec.observe(2, 1, robots, job)).toEqual([]); // Still lying: the same fall.
  expect(rec.fallen).toEqual(["g1-01"]);
  world.readings.set("g1-01", reading(0.75));
  rec.observe(3, 1.5, robots, job);
  expect(rec.falls[0]!.recoveredTick).toBe(3);
  expect(rec.fallen).toEqual([]);
  world.readings.set("g1-01", reading(0.1, { fallen: true }));
  rec.observe(4, 2, robots, () => null);
  expect(rec.report().falls.map((f) => [f.tick, f.job])).toEqual([[1, "soup-water"], [4, null]]);
  expect(rec.report().fallenAtEnd).toEqual(["g1-01"]);
  // A per-tick check of the lying robot is suspended, and counted, rather than ending the run.
  rec.suspendCheck("optimus-arm-chest");
  rec.suspendCheck("optimus-arm-chest");
  expect(rec.report().suspendedChecks).toEqual({ "optimus-arm-chest": 2 });
});

/** The arm-dog's ten seconds before a recorded fall, as the recorder keeps them. */
const armdog: LegSample[] = recordedFall.rows.map((row) => ({
  tick: row[0]!, bumper: [0, null, null],
  feet: [0, 1, 2, 3].map((k) => [row[1 + 2 * k] === 1, row[2 + 2 * k]!] as const),
  knees: Object.fromEntries(recordedFall.knees.map((joint, k) => [joint, row[9 + k]!])),
}));

test("a recorded fall shows the foot that was planted in the air first, then the leg that went straight under it", () => {
  const signs = fallSigns(armdog, recordedFall.fallTick);
  // Mid-trot at tick 553 the controller counted all four feet as planted; the right hind one hung unloaded for 8 ticks.
  expect(signs.map((s) => [s.kind, s.tick, s.at])).toEqual([["unloaded plant", 553, "foot 3"], ["straight leg", 558, "hind.right.shank"]]);
  expect(signs[0]!.worst).toBe(8);
  expect(signs[1]!.worst).toBeLessThan(0.01);
  expect(fallSignsNote({ tick: recordedFall.fallTick, signs })).toBe(
    "unloaded plant 5.0 s before (foot 3, 8 ticks); straight leg 4.8 s before (hind.right.shank, 0.00 rad)");
  // The same trot up to that tick has no sign: a fall there would be a plain loss of balance.
  const before = armdog.filter((s) => s.tick < 553);
  expect(before.length).toBe(150);
  expect(fallSigns(before, 553 + 29)).toEqual([]);
  expect(fallSignsNote({ tick: 582, signs: [] })).toBe("none");
  expect(fallSignsNote({ tick: 582 })).toBe("not recorded");
});

test("a push in the seconds before a fall is its sign; one during the topple, the floor's or the robot's own is not", () => {
  const world = new ScriptedWorld(), rec = new WorldShiftRecorder(world);
  const touch = (forceN: number, other: string | null) => reading(0.75, { bumper: { ...reading(0).bumper, forceN, link: "left.hand.little.mcp", with: other } });
  const fallAfter = (from: number, at: (tick: number) => WorldRobotReading) => {
    for (let tick = from; tick < from + 100; tick++) {
      world.readings.set("g1-01", at(tick - from));
      rec.observe(tick, tick / 30, robots, () => null);
    }
    world.readings.set("g1-01", reading(0.2, { fallen: true }));
    return rec.observe(from + 100, 0, robots, () => null)[0]!.signs;
  };
  // 230 N on a fixed edge for 10 ticks, 60 ticks before the fall.
  expect(fallAfter(0, (k) => (k >= 40 && k < 50 ? touch(k === 44 ? 230 : 120, "static") : reading(0.75))))
    .toEqual([{ kind: "contact", tick: 40, at: "left.hand.little.mcp on static", worst: 230 }]);
  expect(fallAfter(1000, (k) => (k > 75 ? touch(900, "static") : k === 20 ? touch(60, "self") : k === 30 ? touch(19, "static") : reading(0.75))))
    .toEqual([]);
});

test("QP failures and the world's counters accumulate across world rebuilds", () => {
  const world = new ScriptedWorld(), rec = new WorldShiftRecorder(world);
  const qp = (n: number) => reading(0.75, { controller: { ...reading(0).controller, qpFailures: n } });
  world.readings.set("g1-01", qp(0));
  rec.observe(0, 0, robots, () => "board");
  world.readings.set("g1-01", qp(3));
  world.counters = { splits: 2, culled: 5, narrowphaseErrors: 0 };
  rec.observe(1, 0, robots, () => "board");
  // The roster changed: a new world, its counters from zero.
  world.builds = 2;
  world.readings.set("g1-01", qp(1));
  world.counters = { splits: 1, culled: 0, narrowphaseErrors: 1 };
  rec.observe(2, 0, robots, () => "wash");
  rec.observe(3, 0, robots, () => "wash");
  const r = rec.report();
  expect(r.qpFailures).toEqual({ total: 4, byRobot: { "g1-01": { count: 4, firstTick: 1, firstJob: "board", lastTick: 2 } } });
  expect(r.splitSubsteps).toEqual({ total: 3, firstTick: 1, lastTick: 2 });
  expect(r.contactsCulled).toEqual({ total: 5, firstTick: 1, lastTick: 1 });
  expect(r.narrowphaseErrors).toEqual({ total: 1, firstTick: 2, lastTick: 2 });
  expect(r.builds).toBe(2);
});

test("world diagnostic counters survive empty-roster teardown without wiping or double-counting on respawn", () => {
  const world = new ScriptedWorld(), rec = new WorldShiftRecorder(world);
  world.readings.set("g1-01", reading(0.75));
  world.counters = { splits: 4, culled: 9, narrowphaseErrors: 2 };
  rec.observe(0, 0, robots, () => "board");

  // WorldFleet.sync([], []) frees the native world without incrementing builds, resetting diagnostics to zero.
  world.readings.clear();
  world.counters = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  rec.observe(1, 0.1, [], () => null);
  rec.observe(2, 0.2, [], () => null);
  const empty = rec.report();
  expect(empty.splitSubsteps).toEqual({ total: 4, firstTick: 0, lastTick: 0 });
  expect(empty.contactsCulled).toEqual({ total: 9, firstTick: 0, lastTick: 0 });
  expect(empty.narrowphaseErrors).toEqual({ total: 2, firstTick: 0, lastTick: 0 });
  expect(empty.builds).toBe(1);

  // Subsequent respawn increments builds and must add only the new build's diagnostics, never double-counting build 1.
  world.builds = 2;
  world.readings.set("g1-01", reading(0.75));
  world.counters = { splits: 1, culled: 0, narrowphaseErrors: 3 };
  rec.observe(3, 0.3, robots, () => "wash");
  const respawned = rec.report();
  expect(respawned.splitSubsteps).toEqual({ total: 5, firstTick: 0, lastTick: 3 });
  expect(respawned.contactsCulled).toEqual({ total: 9, firstTick: 0, lastTick: 0 });
  expect(respawned.narrowphaseErrors).toEqual({ total: 5, firstTick: 0, lastTick: 3 });
  expect(respawned.builds).toBe(2);
});

function contact(a: string, b: string): ContactPoint {
  return { a: { agent: a, shape: 0 }, b: { agent: b, shape: 0 }, toi: 0.5, pass: 0, point: [0, 0, 0], normal: [0, 0, 1], gap_m: 0.001 };
}

test("coverage counts world-robot ticks cut short by cooks, the mobile arm, or loads they carry", () => {
  const owner = (agent: string) => ({ "chef-prep": "chef-prep", "mobile-manip-01": "mobile-manip-01", "soup-pan": "chef-prep" } as Record<string, string>)[agent] ?? null;
  expect(outsideScalers("g1-01", 1, [contact("g1-01", "chef-prep")], owner)).toEqual([]);
  expect(outsideScalers("g1-01", 0.4, [contact("g1-01", "optimus-01")], owner)).toEqual([]);
  expect(outsideScalers("g1-01", 0.4, [contact("soup-pan", "g1-01"), contact("g1-01", "mobile-manip-01")], owner))
    .toEqual(["chef-prep", "mobile-manip-01"]);
  expect(outsideScalers("g1-01", 0, [{ ...contact("g1-01", "x"), b: { fixture: "fx_range", shape: 1 } }], owner)).toEqual([]);
  const rec = new WorldShiftRecorder(new ScriptedWorld());
  rec.tallyAcceptance("g1-01", 1, []);
  rec.tallyAcceptance("g1-01", 0.5, []);
  rec.tallyAcceptance("g1-01", 0.5, ["chef-prep"]);
  rec.tallyAcceptance("optimus-01", 0.2, ["chef-prep", "mobile-manip-01"]);
  const c = rec.report().coverage;
  expect(c).toMatchObject({ worldRobotTicks: 4, scaledTicks: 3, scaledByNonWorldTicks: 2, fraction: 0.5,
    byBody: { "chef-prep": 2, "mobile-manip-01": 1 } });
  expect(c.byRobot["g1-01"]).toEqual({ ticks: 3, scaled: 2, byNonWorld: 1 });
});

test("packet safety samples and their tally: clearance, time to contact, collisions, impulses, self-contacts excluded", () => {
  const robot = (id: string, x: number, vx: number, bumper = 0): PacketRobot => ({ id, pose_blender_m: { x, y: 1, yaw: 0 },
    velocity: { linear_mps: [vx, 0, 0], angular_rps: [0, 0, 0] }, mechanics: { contact: { bumper_force_n: bumper } } });
  const a = robot("g1-01", 1, 0.5), b = robot("optimus-01", 2.5, 0);
  const wall = { id: "wall", min: [4, 0] as const, max: [5, 2] as const };
  const s = packetSafetySample(3, a, [a, b], () => 0.25, [wall], [{ id: "chef-prep", x: 1, y: 3, r: 0.25, vx: 0, vy: 0 }]);
  // Robot b's disc is nearest: 1.5 m apart less two 0.25 m radii; closing at 0.5 m/s it is 2 s away.
  expect(s.clearance_m).toBeCloseTo(1.0, 12);
  expect(s.nearest).toBe("optimus-01");
  expect(s.ttc_s).toBeCloseTo(2, 9);
  expect(s.ttc_with).toBe("optimus-01");
  expect(s).toMatchObject({ t: 3, x: 1, y: 1, vx: 0.5, contact_n: 0, contact_peak_n: 0, contact_with: null });
  const tally = new SafetyTally(), dt = 1 / 30;
  const sample = (contact_n: number, contact_with: string | null, ttc: number | null, speed = 0.5) =>
    ({ ...s, id: "g1-01", contact_n, contact_peak_n: contact_n, contact_with, ttc_s: ttc, ttc_speed_mps: speed });
  tally.observe(dt, [sample(0, null, 2)]);
  tally.observe(dt, [sample(30, "static", 0.4)]); // A collision begins, and a near miss.
  tally.observe(dt, [sample(40, "static", 0.4)]); // The same contact: no new event.
  tally.observe(dt, [sample(0, null, 0.8, 0.1)]); // Under 1 s, but closing too slowly for a near miss.
  tally.observe(dt, [sample(3000, "self", null)]); // Its own links: neither a collision nor impulse.
  tally.observe(dt, [sample(25, "optimus-01", null)]);
  tally.observeContacts(3);
  tally.observeContacts(0);
  const r = tally.report();
  // Nobody graded its encounters: the receipt has no such counts. Graded, it counts the ticks and the exceedances.
  expect("pflGradedTicks" in r.byRobot["g1-01"]!).toBe(false);
  const graded = new SafetyTally();
  for (const pfl_exceed of [null, false, true, true]) graded.observe(dt, [{ ...sample(0, null, null), pfl_exceed }]);
  expect(graded.byRobot["g1-01"]).toMatchObject({ ticks: 4, pflGradedTicks: 3, pflExceedTicks: 2, collisionEvents: 0 });
  expect(r.byRobot["g1-01"]).toMatchObject({ ticks: 6, collisionEvents: 2, nearMissTicks: 2, ttcUnder1sTicks: 3 });
  expect(r.byRobot["g1-01"]!.contactImpulseNs).toBeCloseTo((30 + 40 + 25) * dt, 12);
  expect(r.byRobot["g1-01"]!.minClearanceM).toBeCloseTo(1.0, 12);
  expect(r).toMatchObject({ contactPoints: 3, contactTicks: 1 });
});

test("world shift uses integrated impulse even at zero, below threshold and with a stale steering packet", () => {
  const robot = { id: "g1", pose_blender_m: { x: 0, y: 0, yaw: 0 },
    velocity: { linear_mps: [0, 0], angular_rps: [0, 0, 0] }, mechanics: { contact: { bumper_force_n: 600 } } };
  const tally = new SafetyTally();
  const tick = (forceN: number, lastN: number, impulseNs: number, other: string) => {
    const b = { forceN, lastN, impulseNs, with: other, link: "shin", point: null, substepS: .002 };
    const s = packetSafetySample(0, robot, [robot], () => .2, [], [], b);
    tally.observe(1 / 30, [{ id: robot.id, ...s }]);
  };
  tick(20, 0, .04, "static");
  tick(120, 7, .31, "static");
  tick(9, 9, .018, "static");
  tick(200, 0, 0, "self");
  tick(25, 0, .05, "optimus");
  const row = tally.byRobot.g1;
  if (!row) throw Error("missing G1 safety tally");
  expect(row.collisionEvents).toBe(2);
  expect(row.contactImpulseNs).toBeCloseTo(.04 + .31 + .018 + .05, 12);
});

test("the progress key changes with jobs done, holders, phases and work, not with map order", () => {
  const a = { id: "wash", worker: "optimus-01", phase: "deliver", progress: 3 };
  const b = { id: "knife", worker: "chef-prep", phase: "collect", progress: 0 };
  const empty = { soup: 0, pasta: 0, broccoli: 0 };
  const key = progressKey(4, [a, b], empty);
  expect(progressKey(4, [b, a], empty)).toBe(key);
  expect(progressKey(5, [a, b], empty)).not.toBe(key);
  expect(progressKey(4, [{ ...a, progress: 3.1 }, b], empty)).not.toBe(key);
  expect(progressKey(4, [{ ...a, phase: "collect" }, b], empty)).not.toBe(key);
  expect(progressKey(4, [a], empty)).not.toBe(key);
});

test("the probe credits soup landed in the pan while motion and airborne soup still time out", () => {
  const probing = [{ id: "probe", worker: "chef-prep", phase: "collect", progress: 0 }];
  const portions = { soup: 0, pasta: 0, broccoli: 0 };
  const transfer = { depositedKg: 0, strokes: 0, airborneKg: 0, spilledKg: 0 };
  const key = () => progressKey(17, probing, portions, transfer);
  const start = key();
  transfer.strokes++;
  transfer.airborneKg = .22;
  expect(key()).toBe(start);
  transfer.airborneKg = 0;
  transfer.spilledKg = .22;
  expect(key()).toBe(start);
  transfer.strokes++;
  transfer.depositedKg = .22;
  const ladled = key();
  expect(ladled).not.toBe(start);
  // The two-handed pour adds mass without another ladle stroke.
  transfer.depositedKg += 3.68;
  expect(key()).not.toBe(ladled);
});

test("the pass credits landed portions while the serving labour clock stays fixed", () => {
  // One cook at the pass. From 135 s to 435 s the cook served 16 bowls
  // of soup after the timed part of the job reached 84.733 s.
  const serving = [{ id: "serve", worker: "chef-prep", phase: "collect", progress: 84.73333333333109 }];
  const start = { soup: 0, pasta: 25, broccoli: 0 };
  const before = progressKey(0, serving, start);
  expect(progressKey(0, serving, { ...start, soup: 16 })).not.toBe(before);
  expect(progressKey(0, serving, { ...start, pasta: 24 })).not.toBe(before);
  expect(progressKey(0, serving, { ...start })).toBe(before);
  const side = [{ ...serving[0]!, id: "broccoli-serve" }];
  const last = { ...start, soup: 25, broccoli: 24 };
  expect(progressKey(1, side, { ...last, broccoli: 25 })).not.toBe(progressKey(1, side, last));
  expect(progressKey(1, side, { ...last })).toBe(progressKey(1, side, last));
});

test("DelayedWorldPhysics records stepped poses for synced robots without pre-step seeding and WorldShiftRecorder prunes departed fallen robots", () => {
  // 1. DelayedWorldPhysics: sync() -> step() -> read() returns the first stepped pose (matching WorldWorkerFleet
  //    and paused body swaps), while multiple unread steps after sync()/rebuild still honour full read delay.
  const spawn = [{ id: "g1-01", archetype: "g1", x: 0, y: 0, yaw: 0 }];
  for (const delay of [0, 1, 2, 3]) {
    const world = new CountingWorld();
    const late = new DelayedWorldPhysics(world, delay);
    late.sync(spawn, []);
    late.step(1 / 30);
    expect(late.read("g1-01")!.t[2]).toBe(1);
    // Multiple steps after a rebuild sync() with no intervening reads must keep delay from the first stepped pose.
    world.sync = () => { world.builds++; world.steps = 100; };
    late.sync(spawn, []);
    late.step(1 / 30);
    late.step(1 / 30);
    late.step(1 / 30);
    expect(late.read("g1-01")!.t[2]).toBe(Math.max(101, 103 - delay));
  }

  // 2. WorldShiftRecorder: removing a fallen robot clears `lying`/`trails`/`legs` without marking false recovery.
  const readings = new Map<string, WorldRobotReading>();
  let builds = 1;
  const mockWorld: RecordedWorld = {
    get builds() { return builds; },
    has: (id) => readings.has(id),
    read: (id) => readings.get(id) ?? null,
    linkPoses: () => new Map([["torso", [1, 2, 0.25, 0, 0, 0, 1]]]),
    diagnostics: () => ({ contacts: 0, splits: 0, culled: 0, narrowphaseErrors: 0 }),
  };
  const rec = new WorldShiftRecorder(mockWorld);
  const g1 = { id: "g1-01", archetype_id: "g1", mission_leg: "test" };
  readings.set("g1-01", reading(0.8, { fallen: false }));
  rec.observe(0, 0, [g1], () => "base");
  readings.set("g1-01", reading(0.25, { fallen: true }));
  rec.observe(1, 1 / 30, [g1], () => "base");
  expect(rec.fallen).toEqual(["g1-01"]);
  expect(rec.falls).toHaveLength(1);
  expect(rec.falls[0]!.recoveredTick).toBeNull();

  // Teardown / removal of the fallen robot clears `fallen` and `fallenAtEnd` while keeping `recoveredTick: null`.
  readings.clear();
  rec.observe(2, 2 / 30, [], () => null);
  expect(rec.fallen).toEqual([]);
  expect(rec.report().fallenAtEnd).toEqual([]);
  expect(rec.falls[0]!.recoveredTick).toBeNull();

  // Respawning an upright replacement with the same id must NOT mark the departed fall as recovered,
  // and a subsequent fall's `before` trail must not contain pre-removal samples.
  builds = 2;
  readings.set("g1-01", reading(0.8, { fallen: false }));
  rec.observe(3, 3 / 30, [g1], () => "dry");
  expect(rec.falls[0]!.recoveredTick).toBeNull();
  readings.set("g1-01", reading(0.25, { fallen: true }));
  rec.observe(4, 4 / 30, [g1], () => "dry");
  expect(rec.falls).toHaveLength(2);
  expect(rec.falls[1]!.before.map((s) => s.tick)).toEqual([3, 4]);
});
