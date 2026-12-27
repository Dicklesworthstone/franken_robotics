import { expect, test } from "bun:test";
import { Matrix4, Mesh, Raycaster, Vector3 } from "three";
import { named, roster } from "./figures/archetypes";
import { makers, type Body, type V3 } from "./figures/bodies";
import { envelope, frames, ownPlace, placed } from "./figures/envelope";
import { optimus, optimusCard } from "./figures/optimus";
import { solid } from "./figures/three-kit";
import { articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, poseFromThreeMatrix, solidGap } from "./kitchen/spatial_contacts";

const body = optimus(false);
const idle = optimus(true);
const index = (b: Body, name: string) => {
  const i = b.links.findIndex((l) => l.name === name);
  if (i < 0) throw new Error(`no link ${name}`);
  return i;
};
/** Where a point of a link is in the world at time t, the body standing on the floor at the origin. */
function where(b: Body, name: string, t: number, p: V3 = [0, 0, 0]) {
  const world = frames(b).pose(t, new Matrix4());
  return new Vector3(...p).applyMatrix4(world[index(b, name)]!);
}

test("Optimus is registered as a named humanoid, the first after the eighteen kinds, on the stage and in the makers", () => {
  expect(named[0]).toMatchObject({ id: "optimus", of: "humanoid", name: "Optimus Gen 2" });
  expect(roster.findIndex((a) => a.id === "optimus")).toBe(roster.length - named.length);
  expect(roster.length - named.length).toBe(18);
  expect(roster.find((a) => a.id === a.of)).toBeUndefined();
  expect(roster.find((a) => a.id === "humanoid")).toBeDefined();
  expect(Object.keys(makers).indexOf("optimus")).toBe(18);
});

test("Optimus stands 1.73 m tall, walking or still, and its landmarks are where the photographs put them", () => {
  for (const b of [body, idle]) expect(Math.abs(envelope(b).height - 1.73)).toBeLessThan(0.02);
  // Mid-stance of the left leg, when the pelvis rides highest.
  const t = 0.31 * 1.1;
  const y = (name: string, p?: V3) => where(body, name, t, p).y;
  expect(Math.abs(y("left.hip.pitch") - 0.91)).toBeLessThan(0.02);
  expect(Math.abs(y("left.knee") - 0.5)).toBeLessThan(0.03);
  expect(Math.abs(y("left.ankle.pitch") - 0.092)).toBeLessThan(0.002);
  expect(Math.abs(y("left.shoulder.roll") - 1.4)).toBeLessThan(0.02);
  expect(Math.abs(y("left.elbow") - 1.12)).toBeLessThan(0.03);
  const head = body.links[index(body, "head")]!;
  const lenses = head.parts.filter((p) => p.m === "lens");
  expect(lenses).toHaveLength(2);
  for (const l of lenses) expect(Math.abs(y("head", l.p) - 1.62)).toBeLessThan(0.02);
  // Shoulders 0.53 m across their caps, knees 0.29 m across.
  const cap = body.links[index(body, "right.shoulder.roll")]!.parts.find((p) => p.s === "pod")!;
  const across = (name: string) => where(body, `right.${name}`, t).z - where(body, `left.${name}`, t).z;
  expect(Math.abs(across("shoulder.roll") + 2 * Math.max(cap.d[0], cap.d[2]) - 0.53)).toBeLessThan(0.02);
  const knee = body.links[index(body, "right.knee")]!.parts[0]!;
  expect(Math.abs(across("knee") + knee.d[1] - 0.29)).toBeLessThan(0.02);
});

test("both Optimus kneecaps clear the thigh fork through extension and still strike it in hyperextension", () => {
  const root = new Matrix4();
  for (const side of ["left", "right"]) {
    const knee = index(body, side + ".knee"), thigh = index(body, side + ".hip.pitch");
    const cap = bodyLinkShapes(body.links[knee]!)[1]!;
    const cheeks = bodyLinkShapes(body.links[thigh]!).slice(2, 4);
    expect(cheeks).toHaveLength(2);
    let bend = 0;
    const rig = frames({...body, links: body.links.map((link, i) => i === knee ? {...link, turn: () => bend} : link)});
    const clearance = (angle: number) => {
      bend = angle;
      const joints = rig.pose(0, root);
      const a = poseFromThreeMatrix(joints[knee]!), b = poseFromThreeMatrix(joints[thigh]!);
      return Math.min(...cheeks.map(c => solidGap(cap, a, c, b).gap));
    };
    for (let i = 0; i <= 46; ++i) expect(clearance(-i * 0.05)).toBeGreaterThan(0.001);
    expect(clearance(0.35)).toBeLessThan(-0.001);
  }
});

test("Optimus actuates 42 coordinates: 28 in the body, two in the neck and six in each hand", () => {
  const active = body.links.filter((l) => l.joint !== "free" && l.joint !== "fixed" && !l.passive).map((l) => l.name);
  const count = (re: RegExp) => active.filter((n) => re.test(n)).length;
  expect(count(/^waist\./)).toBe(2);
  expect(count(/^neck\./)).toBe(2);
  expect(count(/\.(shoulder|elbow|forearm|wrist)\b/)).toBe(14);
  expect(count(/\.(hip|knee|ankle)\b/)).toBe(12);
  expect(count(/\.hand\./)).toBe(12);
  expect(active).toHaveLength(42);
  // Each hand has eleven joints: the second joint of each finger and the thumb's last follow the motor before them.
  const passive = body.links.filter((l) => l.passive).map((l) => l.name);
  expect(passive.filter((n) => /\.hand\./.test(n))).toHaveLength(10);
  expect(passive.filter((n) => /\.toe$/.test(n))).toHaveLength(2);
  expect(body.links.filter((l) => l.name.startsWith("right.hand."))).toHaveLength(11);
  // The physics card gives every body actuator a class.
  const classed = (n: string) => optimusCard.joints[n] ?? optimusCard.joints[n.replace(/^(left|right)\./, "*.")];
  for (const n of active.filter((n) => !/\.hand\./.test(n))) expect({ n, ok: optimusCard.actuators[classed(n) ?? ""] !== undefined }).toEqual({ n, ok: true });
});

test("the left side mirrors the right", () => {
  for (const l of body.links.filter((l) => l.name.startsWith("left."))) {
    const r = body.links[index(body, l.name.replace(/^left\./, "right."))]!;
    // Adding 0 makes −0 and 0 the same number.
    expect({ name: l.name, joint: r.joint, at: [r.at[0], r.at[1], 0 - r.at[2]] }).toEqual({ name: l.name, joint: l.joint, at: l.at.map((v) => v + 0) });
    expect(r.parts.length).toBe(l.parts.length);
  }
});

test("an upper-arm cover registered against the chest still collides outside its own bearings", () => {
  for (const side of ["left", "right"]) {
    const roll = side + ".shoulder.roll", pitch = side + ".shoulder.pitch";
    // Register a configuration with the arm already driven into the ribs. Loading
    // this pose must not turn the white chest into a permanent bearing mate.
    const links = body.links.map(link => link.name === roll
      ? { ...link, turn: () => side === "left" ? -0.5 : 0.5 } : link);
    const snapshot = { ...body, links }, world = frames(snapshot).pose(0, new Matrix4());
    const cover = bodyLinkShapes(links[index(body, roll)]!)[0]!;
    const chest = links[index(body, "waist.pitch")]!, casing = bodyLinkShapes(chest);
    const armPose = poseFromThreeMatrix(world[index(body, roll)]!);
    const chestPose = poseFromThreeMatrix(world[index(body, "waist.pitch")]!);
    const gaps = bodyLinkShapeIndices(chest, p => p.s === "optimus-chest")
      .map(i => solidGap(cover, armPose, casing[i]!, chestPose).gap);
    expect(Math.min(...gaps)).toBeLessThan(-0.03);
    const mates = articulatedRobotDef("optimus", links).bearings!.flatMap(([a, i, b, j]) =>
      a === roll && i === 0 ? [b] : b === roll && j === 0 ? [a] : []);
    expect(mates).toContain(pitch);
    expect(mates).toContain(side + ".elbow");
    expect(mates).not.toContain("waist.pitch");
  }
});

test("the thigh fork and shin web meet the knee bearing in the full and distant models", () => {
  const ray = new Raycaster();
  const forward = new Vector3(-1, 0, 0);
  for (const side of ["left", "right"]) {
    for (const [name, samples, z] of [
      [`${side}.hip.pitch`, [-0.34, -0.36, -0.38, -0.4, -0.415], 0.026],
      [`${side}.knee`, [-0.02, -0.04, -0.05, -0.06, -0.08], 0.009],
    ] as const) {
      const link = body.links[index(body, name)]!;
      // These load-bearing surfaces must remain after the close-up actuators and trim are hidden.
      const meshes = link.parts.filter((p) => !p.fine && !p.coarse).map((p) => {
        const mesh = new Mesh(solid(p.s, p.d));
        mesh.matrixWorld.copy(ownPlace(p));
        return mesh;
      });
      for (const y of samples) {
        for (const lateral of [-z, z]) {
          ray.set(new Vector3(0.2, y, lateral), forward);
          expect(ray.intersectObjects(meshes, false).length).toBeGreaterThan(0);
        }
      }
    }
  }
});

test("a planted foot stands flat on the floor and does not slide, and no foot goes through the floor", () => {
  const g = { period: 1.1, duty: 0.62 };
  for (const [side, offset] of [["left", 0], ["right", 0.5]] as const) {
    let first: Vector3 | undefined;
    for (let k = 1; k < 60; k++) {
      // Inside the stance, away from its ends.
      const t = ((k / 60) * g.duty * 0.98 + 0.005 - offset + 1) * g.period;
      const sole = where(body, `${side}.ankle.roll`, t, [0.03, -0.092, 0]);
      sole.x += body.speed * t;
      first ??= sole.clone();
      expect(sole.distanceTo(first)).toBeLessThan(0.0005);
      expect(Math.abs(sole.y)).toBeLessThan(0.0005);
      const world = frames(body).pose(t, new Matrix4());
      const up = new Vector3().setFromMatrixColumn(world[index(body, `${side}.ankle.roll`)]!, 1);
      expect(up.y).toBeGreaterThan(0.99999);
    }
  }
  for (const b of [body, idle])
    for (let k = 0; k < 240; k++) {
      const t = (k / 240) * 2 * 1.21;
      const world = frames(b).pose(t, new Matrix4());
      for (const side of ["left", "right"]) {
        const low: [string, V3][] = [
          ...[-0.065, 0.125].flatMap((x) => [-0.047, 0.047].map((z): [string, V3] => [`${side}.ankle.roll`, [x, -0.092, z]])),
          [`${side}.ankle.roll`, [-0.076, -0.056, 0]],
          ...[0, 0.062].flatMap((x) => [-0.045, 0.045].map((z): [string, V3] => [`${side}.toe`, [x, -0.022, z]])),
        ];
        for (const [link, p] of low) expect(new Vector3(...p).applyMatrix4(world[index(b, link)]!).y).toBeGreaterThan(-0.0015);
      }
    }
});

test("the head looks straight ahead while the chest turns under it, and the hands swing clear of the hips", () => {
  for (let k = 0; k < 40; k++) {
    const t = (k / 40) * 1.1;
    const world = frames(body).pose(t, new Matrix4());
    const ahead = new Vector3().setFromMatrixColumn(world[index(body, "head")]!, 0);
    expect(Math.abs(ahead.z)).toBeLessThan(0.01);
    for (const side of [-1, 1]) {
      const hand = new Vector3().setFromMatrixPosition(world[index(body, `${side < 0 ? "left" : "right"}.wrist.yaw`)]!);
      expect(side * hand.z).toBeGreaterThan(0.2);
    }
  }
});

test("the physics card adds up", () => {
  expect(optimusCard.massKg).toBeCloseTo(63, 6);
  expect(optimusCard.segments.reduce((m, s) => m + s.massKg, 0)).toBeCloseTo(63, 6);
  expect(optimusCard.inertiaYaw).toBeGreaterThan(0.5);
  expect(optimusCard.inertiaYaw).toBeLessThan(2);
  expect(Math.abs(optimusCard.centreOfMassM[2])).toBeLessThan(1e-9);
  expect(optimusCard.centreOfMassM[1]).toBeGreaterThan(0.9);
  expect(optimusCard.centreOfMassM[1]).toBeLessThan(1.15);
  expect(Math.abs(body.speed - optimusCard.nominalSpeed)).toBeLessThan(0.02);
  expect(Object.keys(optimusCard.actuators)).toHaveLength(6);
  expect(optimusCard.battery).toEqual({ kWh: 2.3, volts: 52 });
});

test("Optimus wrist ball-screw rams track live motor overrides at the hand pins", () => {
  const out = new Matrix4();
  for (const [side, s] of [["left", -1], ["right", 1]] as const) {
    const forearm = idle.links[index(idle, `${side}.forearm.roll`)]!;
    const wristPitchLink = idle.links[index(idle, `${side}.wrist.pitch`)]!;
    const balls = forearm.parts.filter((p) => p.s === "ball" && p.span);
    expect(balls).toHaveLength(2);
    const pitch = -0.72, yaw = s * 0.41;
    const motors = { [`${side}.wrist.pitch`]: pitch, [`${side}.wrist.yaw`]: yaw };
    for (const [idx, e] of [-1, 1].entries()) {
      placed(balls[idx]!, ownPlace(balls[idx]!), 0, out, motors);
      const eye = new Vector3().setFromMatrixPosition(out);
      const expected = new Vector3(e * 0.016, -0.012, -s * 0.004)
        .applyAxisAngle(new Vector3(1, 0, 0), yaw)
        .applyAxisAngle(new Vector3(0, 0, 1), pitch)
        .add(new Vector3(...wristPitchLink.at));
      expect(eye.distanceTo(expected)).toBeLessThan(1e-6);
    }
  }
});
