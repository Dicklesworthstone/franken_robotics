import { expect, test } from "bun:test";
import { BD_SPOT_PUBLISHED, MENAGERIE_SPOT_ARM_LINKS, SPOT_HOME, SPOT_KNEE_ZERO, spotEffort, spotMassModel, spotUrdf, spotWorldAngle } from "./kitchen/spot_body";
import { QUAD_ARM } from "./figures/quad-arm";
import { quadArmUrdf } from "./kitchen/robot_urdf";

const deg = (r: number) => r * 180 / Math.PI;
const link = (name: string) => MENAGERIE_SPOT_ARM_LINKS.find((l) => l.name === name)!;

test("Menagerie's Spot masses contradict Boston Dynamics' published weights, and the reconciled body meets them", () => {
  const sum = (pick: (name: string) => boolean) =>
    MENAGERIE_SPOT_ARM_LINKS.filter((l) => pick(l.name)).reduce((s, l) => s + l.mass, 0);
  const arm = sum((n) => n.startsWith("arm_")), base = sum((n) => !n.startsWith("arm_"));
  // The body link alone is about the whole robot's published net weight; the legs come on top of it.
  expect(link("body").mass).toBe(32.86);
  expect(base).toBeCloseTo(50.34, 9);
  expect(base / BD_SPOT_PUBLISHED.netKg).toBeGreaterThan(1.5);
  expect(arm).toBeCloseTo(6.011001, 9);
  const model = spotMassModel(), total = model.links.reduce((s, l) => s + l.mass, 0);
  expect(model.bodyKg).toBeCloseTo(32.5 - 4 * (1.68 + 2.34 + 0.35), 9);
  expect(model.addedArmKg).toBeCloseTo(8 - 6.011001, 9);
  expect(total).toBeCloseTo(BD_SPOT_PUBLISHED.netKg + BD_SPOT_PUBLISHED.armKg, 9);
  // Leg links keep Menagerie's masses and inertias; the body's placeholder isotropic inertia becomes a box's.
  for (const l of model.links.filter((x) => /^(fl|fr|hl|hr)_/.test(x.name))) {
    expect(l.mass).toBe(link(l.name).mass);
    expect(l.inertia).toEqual(link(l.name).inertia);
  }
  const body = model.links.find((l) => l.name === "body")!, h = body.boxes[0]!.half;
  expect(body.inertia[0]).toBeCloseTo(body.mass / 3 * (h[1] ** 2 + h[2] ** 2), 12);
  expect(body.inertia[0]).not.toBeCloseTo(body.inertia[3], 3);
  console.info(JSON.stringify({ menagerieBaseKg: base, menagerieArmKg: arm, reconciledBodyKg: model.bodyKg,
    reconciledTotalKg: total, bdNetKg: BD_SPOT_PUBLISHED.netKg, bdArmKg: BD_SPOT_PUBLISHED.armKg }));
});

test("Menagerie's leg ranges match Boston Dynamics' published range of motion within a degree, but for the hip Y bias", () => {
  for (const leg of ["fl", "fr", "hl", "hr"]) {
    const hx = link(`${leg}_hip`).joint!, kn = link(`${leg}_lleg`).joint!, hy = link(`${leg}_uleg`).joint!;
    expect(deg(hx.upper)).toBeCloseTo(BD_SPOT_PUBLISHED.hipXDeg, 3);
    expect(deg(-hx.lower)).toBeCloseTo(BD_SPOT_PUBLISHED.hipXDeg, 3);
    // Knee: 14-160° from straight, as negative angles here.
    expect(Math.abs(deg(-kn.upper) - BD_SPOT_PUBLISHED.kneeDeg[0])).toBeLessThan(1);
    expect(Math.abs(deg(-kn.lower) - BD_SPOT_PUBLISHED.kneeDeg[1])).toBeLessThan(1);
    // Hip Y: the span is BD's ±91° within 3°; its middle sits ~10° short of BD's 50° bias (a zero-convention
    // difference, recorded, not hidden).
    const span = deg(hy.upper - hy.lower), middle = deg((hy.upper + hy.lower) / 2);
    expect(Math.abs(span - 2 * BD_SPOT_PUBLISHED.hipYDeg)).toBeLessThan(3);
    expect(middle).toBeGreaterThan(37);
    expect(middle).toBeLessThan(BD_SPOT_PUBLISHED.hipYBiasDeg - 8);
  }
  // The home keyframe stands inside every range.
  for (const l of MENAGERIE_SPOT_ARM_LINKS) {
    if (!l.joint) continue;
    const q = SPOT_HOME[l.joint.name]!;
    expect([l.joint.name, q >= l.joint.lower - 1e-9 && q <= l.joint.upper + 1e-9]).toEqual([l.joint.name, true]);
  }
});

test("the authored arm-dog's arm already has Spot's arm lengths; its trotter body and efforts are invented", () => {
  expect(link("arm_link_el0").xyz[0]).toBe(QUAD_ARM.upperM);
  expect(link("arm_link_el1").xyz[0]).toBe(QUAD_ARM.foreM);
  expect(link("arm_link_fngr").xyz[0]).toBe(QUAD_ARM.wristM);
  expect(Math.abs(link("arm_link_el1").xyz[2] - QUAD_ARM.elbowOffsetM)).toBeLessThan(0.004);
  const old = quadArmUrdf(), model = spotMassModel();
  const upper = Math.hypot(...link("fl_lleg").xyz), lower = -link("fl_lleg").spheres[0]!.center[2];
  const table = {
    totalKg: [old.massKg, model.links.reduce((s, l) => s + l.mass, 0)],
    armKg: [QUAD_ARM.armMassKg, BD_SPOT_PUBLISHED.armKg],
    legEffortNm: [48, spotEffort("fl_kn")],
    armEffortNm: [30, spotEffort("arm_sh0")],
    upperLegM: [null, upper],
    lowerLegM: [null, lower],
    hipSpacingM: [null, 2 * link("fl_hip").xyz[0]],
  };
  // The authored body's URDF weighs 32.114 kg against its declared 32 kg (its volume sharing; recorded here).
  expect(old.massKg).toBeCloseTo(32.11440910525824, 9);
  expect(QUAD_ARM.massKg).toBe(32);
  expect(table.totalKg[1]).toBeCloseTo(40.5, 9);
  console.info(JSON.stringify({ oldVsSpot: table }));
});

test("the world's Spot fixture is this module's URDF", async () => {
  const fixture = await Bun.file(new URL("../../apps/kitchen_world_wasm/tests/fixtures/spot.urdf", import.meta.url)).text();
  expect(fixture).toBe(spotUrdf());
  // Four foot spheres, a box per collision-bearing link, and every joint with a range and an effort.
  expect(fixture.match(/<sphere radius="0.036"\/>/g)).toHaveLength(4);
  expect(fixture.match(/type="revolute"/g)).toHaveLength(19);
  expect(fixture.match(/type="fixed"/g)).toHaveLength(1);
});

test("each knee is re-zeroed at Menagerie's home bend without moving the leg", () => {
  const urdf = spotUrdf();
  for (const leg of ["fl", "fr", "hl", "hr"]) {
    const kn = link(`${leg}_lleg`).joint!;
    const xml = urdf.match(new RegExp(`<joint name="${leg}_kn".*?</joint>`))![0];
    const pitch = Number(xml.match(/rpy="0 (\S+) 0"/)![1]), lower = Number(xml.match(/lower="(\S+)"/)![1]);
    const upper = Number(xml.match(/upper="(\S+)"/)![1]);
    expect(pitch).toBe(SPOT_KNEE_ZERO);
    // The world imports at zero, which must lie in the range; Menagerie's own range excludes it.
    expect(kn.lower < 0 && kn.upper < 0).toBe(true);
    expect(lower < 0 && upper > 0).toBe(true);
    // Same axis (y): the frame pitch plus the world angle is Menagerie's angle, at every angle in the range.
    for (const q of [kn.lower, -1.8, -1.0, kn.upper]) {
      const world = spotWorldAngle(`${leg}_kn`, q);
      expect(pitch + world).toBeCloseTo(q, 12);
      expect(world >= lower - 1e-9 && world <= upper + 1e-9).toBe(true);
    }
  }
  // Every other joint keeps Menagerie's frame and range.
  expect(urdf.match(/rpy="0 -1\.8 0"/g)).toHaveLength(4);
  expect(spotWorldAngle("fl_hy", 1.04)).toBe(1.04);
});
