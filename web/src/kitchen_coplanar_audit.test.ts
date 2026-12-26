import { describe, expect, test } from "bun:test";
import {
  type CameraSpec,
  classifyPair,
  depthUnitM,
  findPlanePairs,
  isClosedOutward,
  kitchenCameras,
  requiredSeparationM,
  SolidIndex,
  type SurfaceMeta,
  visibleDistanceM,
} from "./kitchen/coplanar_audit";

type V = [number, number, number];

/** Two triangles of a rectangle spanned from `o` by edge vectors `u` and `w`, wound so the normal is u × w. */
function quad(o: V, u: V, w: V): number[] {
  const p = (a: number, b: number): V => [o[0] + a * u[0] + b * w[0], o[1] + a * u[1] + b * w[1], o[2] + a * u[2] + b * w[2]];
  return [...p(0, 0), ...p(1, 0), ...p(1, 1), ...p(0, 0), ...p(1, 1), ...p(0, 1)];
}

/** y of each corner of quad([0.2, 0.2, z], [0.5, 0, 0], [0, 0.5, 0]), in its order. */
const quadY = [0.2, 0.2, 0.7, 0.2, 0.7, 0.7];

/** Rotate a vector about the x axis by `deg`. */
function rotX(v: V, deg: number): V {
  const r = (deg * Math.PI) / 180, c = Math.cos(r), s = Math.sin(r);
  return [v[0], c * v[1] - s * v[2], s * v[1] + c * v[2]];
}

function soup(...surfaces: number[][]) {
  const positions = surfaces.flat();
  const surface: number[] = [];
  surfaces.forEach((s, i) => { for (let t = 0; t < s.length / 9; t++) surface.push(i); });
  return { positions, surface };
}

const opts = { maxSeparationM: 0.006, maxAngleDeg: 1, minAreaM2: 1e-7 };

function meta(over: Partial<SurfaceMeta> = {}): SurfaceMeta {
  return {
    path: "s", owner: "fixture", side: 0, transparent: false, depthWrite: true, depthTest: true,
    offsetFactor: 0, offsetUnits: 0, layers: 1, look: "steel", textured: false, closed: false, ...over,
  };
}

const cameras = kitchenCameras(25, 70);
const nowhere = () => false;

describe("depth precision", () => {
  test("required separations follow the depth and snapping model", () => {
    const main = cameras.find((c) => c.name === "main")!;
    // A 2 cm handle on the overview stays a pixel wide out to about 35 m.
    const z = visibleDistanceM(main, 0.02 * 0.02);
    expect(z).toBeCloseTo(35.15, 1);
    // 2 units of 24-bit depth at near 0.18 m (0.82 mm) plus 1/256 of a 2 cm pixel (0.08 mm).
    expect(requiredSeparationM(main, z) * 1000).toBeCloseTo(0.897, 2);
    const eye = cameras.find((c) => c.name === "robot-eye")!;
    // A 2 m wall patch fills pixels across the whole room for a robot's 256² eye: 2.5 mm at 25 m.
    expect(requiredSeparationM(eye, visibleDistanceM(eye, 4)) * 1000).toBeCloseTo(2.46, 1);
  });
});

describe("depth buffers and vantage", () => {
  test("logarithmic and reversed-Z depth resolve hundredths of a millimetre at the overview's reach", () => {
    const log = kitchenCameras(25, 70, { depth: "log" }).find((c) => c.name === "main")!;
    expect(depthUnitM(log, 70) * 1e6).toBeCloseTo((71 * Math.log(89)) / 2 ** 24 * 1e6, 6);
    const reversed = kitchenCameras(25, 70, { depth: "reversed" }).find((c) => c.name === "main")!;
    expect(depthUnitM(reversed, 70)).toBeCloseTo(70 / 2 ** 23, 12);
    const fixed = kitchenCameras(25, 70).find((c) => c.name === "main")!;
    expect(depthUnitM(log, 70)).toBeLessThan(depthUnitM(fixed, 70) / 50);
  });

  test("a near plane that grows with orbit distance shrinks a far depth unit; close up it stays 0.18 m", () => {
    const scaled = kitchenCameras(25, 70, { mainNearScale: 0.02 }).find((c) => c.name === "main")!;
    const fixed = kitchenCameras(25, 70).find((c) => c.name === "main")!;
    expect(depthUnitM(scaled, 5)).toBe(depthUnitM(fixed, 5));
    expect(depthUnitM(scaled, 70) / depthUnitM(fixed, 70)).toBeCloseTo(0.18 / (0.02 * (70 - 12.5)), 6);
  });

  test("logarithmic depth ignores polygon offsets; reversed-Z keeps the slope factor", () => {
    const up = quad([0, 0, 0], [1, 0, 0], [0, 1, 0]);
    const exact = findPlanePairs(...Object.values(soup(up, quad([0.2, 0.2, 0], [0.5, 0, 0], [0, 0.5, 0]))) as [number[], number[]], opts)[0]!;
    const decal = meta({ look: "handle", offsetFactor: -0.05, offsetUnits: -4 });
    expect(classifyPair(exact, [meta(), decal], kitchenCameras(25, 70, { depth: "log" }), nowhere).class).toBe("VISIBLE");
    expect(classifyPair(exact, [meta(), decal], kitchenCameras(25, 70, { depth: "reversed" }), nowhere).class).toBe("resolved");
    expect(classifyPair(exact, [meta(), meta({ look: "handle", offsetUnits: -4 })], kitchenCameras(25, 70, { depth: "reversed" }), nowhere).class)
      .toBe("VISIBLE");
  });

  test("a face that looks down from below every camera's reach is out of sight", () => {
    const low = (y: number) => findPlanePairs(...Object.values(soup(
      quad([0, y, 0], [1, 0, 0], [0, 0, 1]), quad([0.2, y, 0.2], [0.5, 0, 0], [0, 0, 0.5]))) as [number[], number[]], opts)[0]!;
    // Two faces looking down (-y) 14 mm up: no camera gets under them. At 1 m a robot's eye can.
    expect(classifyPair(low(0.014), [meta(), meta({ look: "handle" })], cameras, nowhere).class).toBe("hidden");
    expect(classifyPair(low(1), [meta(), meta({ look: "handle" })], cameras, nowhere).class).toBe("VISIBLE");
  });

  test("faces that look down are only seen from inside the room", () => {
    const main = kitchenCameras(25, 70).find((c) => c.name === "main")!;
    expect(visibleDistanceM(main, 4)).toBe(70);
    expect(visibleDistanceM(main, 4, true)).toBe(25);
  });
});

describe("finding pairs", () => {
  const up = (z: number, x0 = 0): number[] => quad([x0, 0, z], [1, 0, 0], [0, 1, 0]);

  test("coincident overlapping faces, with the overlap's exact area", () => {
    const { positions, surface } = soup(up(0), quad([0.5, 0.25, 0], [1, 0, 0], [0, 0.5, 0]));
    const pairs = findPlanePairs(positions, surface, opts);
    expect(pairs).toHaveLength(1);
    expect(pairs[0]!.minSeparationM).toBeLessThan(1e-12);
    expect(pairs[0]!.areaM2).toBeCloseTo(0.25, 9);
    expect(pairs[0]!.sameFacing).toBe(true);
  });

  test("a 1 mm gap is found and measured; a 10 mm gap is beyond the search", () => {
    const near = findPlanePairs(...Object.values(soup(up(0), up(0.001))) as [number[], number[]], opts);
    expect(near).toHaveLength(1);
    expect(near[0]!.minSeparationM).toBeCloseTo(0.001, 9);
    expect(findPlanePairs(...Object.values(soup(up(0), up(0.01))) as [number[], number[]], opts)).toHaveLength(0);
  });

  test("faces 2° apart are not parallel; 0.5° apart are", () => {
    const tilted = (deg: number) => quad([0, 0, 0.0005], [1, 0, 0], rotX([0, 1, 0], deg));
    expect(findPlanePairs(...Object.values(soup(up(0), tilted(2))) as [number[], number[]], opts)).toHaveLength(0);
    expect(findPlanePairs(...Object.values(soup(up(0), tilted(0.5))) as [number[], number[]], opts)).toHaveLength(1);
  });

  test("gaps are local: slightly tilted faces 20 m from the origin are still found", () => {
    const a = quad([20, 20, 3], [0.4, 0, 0], [0, 0.4, 0]);
    const b = quad([20.1, 20.1, 3.0005], [0.4, 0, 0], rotX([0, 0.4, 0], 0.05));
    const pairs = findPlanePairs(...Object.values(soup(a, b)) as [number[], number[]], opts);
    expect(pairs).toHaveLength(1);
    expect(pairs[0]!.minSeparationM).toBeLessThan(0.001);
  });

  test("normals on either side of a normal-cell boundary are paired", () => {
    // Sweep the tilt so that some pair of normals straddles a cell edge; every close pair must be found.
    // Both faces are built flat (b 0.4 mm above a and tilted 0.3° about its own centre) and then turned
    // together, so their gap stays local while their normals sweep across cell edges.
    const turn = (pts: number[], deg: number) => {
      const out: number[] = [];
      for (let i = 0; i < pts.length; i += 3) out.push(...rotX([pts[i]!, pts[i + 1]!, pts[i + 2]!], deg));
      return out;
    };
    const flatA = quad([0, 0, 0], [1, 0, 0], [0, 1, 0]);
    const flatB = quad([0.2, 0.2, 0.0004], [0.5, 0, 0], [0, 0.5, 0]).map((v, i) =>
      i % 3 === 2 ? v + Math.tan((0.3 * Math.PI) / 180) * (quadY[Math.floor(i / 3)]! - 0.45) : v);
    for (let deg = 0; deg < 6; deg += 0.37) {
      const pairs = findPlanePairs(...Object.values(soup(turn(flatA, deg), turn(flatB, deg))) as [number[], number[]], opts);
      expect(pairs).toHaveLength(1);
    }
  });

  test("faces that only share an edge do not overlap", () => {
    expect(findPlanePairs(...Object.values(soup(up(0), up(0, 1))) as [number[], number[]], opts)).toHaveLength(0);
  });

  test("touching faces (back to back) are paired as opposite-facing", () => {
    const down = quad([0, 0, 0], [0, 1, 0], [1, 0, 0]);
    const pairs = findPlanePairs(...Object.values(soup(up(0), down)) as [number[], number[]], opts);
    expect(pairs).toHaveLength(1);
    expect(pairs[0]!.sameFacing).toBe(false);
  });

  test("faces straddling the 45° opposite-sign canonical normal seam are paired with exact facing and outer side", () => {
    // Rotate around x by 44.9° and 45.1°: normals are (0, -sin θ, cos θ) with opposing signs across θ = 45°.
    const turn = (pts: number[], deg: number) => {
      const out: number[] = [];
      for (let i = 0; i < pts.length; i += 3) out.push(...rotX([pts[i]!, pts[i + 1]!, pts[i + 2]!], deg));
      return out;
    };
    const baseA = quad([-0.25, -0.25, 0], [0.5, 0, 0], [0, 0.5, 0]);
    const frontB = quad([-0.25, -0.25, 0.001], [0.5, 0, 0], [0, 0.5, 0]);
    const backB = quad([-0.25, -0.25, 0.001], [0, 0.5, 0], [0.5, 0, 0]);
    for (const [degA, degB] of [[44.9, 45.1], [45.1, 44.9], [45 - 1e-12, 45 + 1e-12]] as const) {
      const same = findPlanePairs(...Object.values(soup(turn(baseA, degA), turn(frontB, degB))) as [number[], number[]], opts);
      expect(same).toHaveLength(1);
      expect(same[0]!.sameFacing).toBe(true);
      expect(same[0]!.outer).toBe(1);
      expect(same[0]!.minSeparationM).toBeLessThan(0.002);

      const opp = findPlanePairs(...Object.values(soup(turn(baseA, degA), turn(backB, degB))) as [number[], number[]], opts);
      expect(opp).toHaveLength(1);
      expect(opp[0]!.sameFacing).toBe(false);
    }
  });
});

describe("classifying pairs", () => {
  const up = quad([0, 0, 0], [1, 0, 0], [0, 1, 0]);
  const down = quad([0, 0, 0], [0, 1, 0], [1, 0, 0]);
  const exact = findPlanePairs(...Object.values(soup(up, quad([0.2, 0.2, 0], [0.5, 0, 0], [0, 0.5, 0]))) as [number[], number[]], opts)[0]!;
  const touching = findPlanePairs(...Object.values(soup(up, down)) as [number[], number[]], opts)[0]!;

  test("front-sided faces back to back are never drawn together; double-sided ones fight", () => {
    expect(classifyPair(touching, [meta(), meta({ look: "glass" })], cameras, nowhere).class).toBe("hidden");
    expect(classifyPair(touching, [meta({ side: 2 }), meta({ side: 2, look: "glass" })], cameras, nowhere).class)
      .toBe("VISIBLE");
  });

  test("one untextured material fights without showing; a textured or different one shows", () => {
    expect(classifyPair(exact, [meta(), meta()], cameras, nowhere).class).toBe("same-look");
    expect(classifyPair(exact, [meta({ textured: true }), meta({ textured: true })], cameras, nowhere).class).toBe("VISIBLE");
    expect(classifyPair(exact, [meta(), meta({ look: "handle" })], cameras, nowhere).class).toBe("VISIBLE");
  });

  test("translucent faces that write no depth blend; one opaque face still fights a translucent one", () => {
    const glass = meta({ transparent: true, depthWrite: false, look: "glass" });
    expect(classifyPair(exact, [glass, { ...glass, look: "water" }], cameras, nowhere).class).toBe("blended");
    expect(classifyPair(exact, [meta(), glass], cameras, nowhere).class).toBe("VISIBLE");
  });

  test("a polygon offset resolves coincident faces once it exceeds two depth units and the snapping", () => {
    expect(classifyPair(exact, [meta(), meta({ look: "handle", offsetFactor: -1, offsetUnits: -4 })], cameras, nowhere).class)
      .toBe("resolved");
    expect(classifyPair(exact, [meta(), meta({ look: "handle", offsetUnits: -4 })], cameras, nowhere).class).toBe("resolved");
    const oneUnit = classifyPair(exact, [meta(), meta({ look: "handle", offsetUnits: -1 })], cameras, nowhere);
    expect(oneUnit.class).toBe("VISIBLE");
    expect(oneUnit.effectiveM).toBeLessThan(oneUnit.requiredM);
  });

  test("a gap larger than every camera needs is resolved", () => {
    const gap = findPlanePairs(...Object.values(soup(up, quad([0.2, 0.2, 0.005], [0.5, 0, 0], [0, 0.5, 0]))) as [number[], number[]], opts)[0]!;
    expect(classifyPair(gap, [meta(), meta({ look: "handle" })], cameras, nowhere).class).toBe("resolved");
  });

  test("faces on layers no camera renders are hidden", () => {
    expect(classifyPair(exact, [meta({ layers: 1 << 31 }), meta({ look: "handle" })], cameras, nowhere).class).toBe("hidden");
  });

  test("faces that look into a closed solid cannot be seen", () => {
    // Two stacked faces looking down onto the top of a closed box.
    const box = closedBox([0, 0, -1], [1, 1, 0]);
    const a = quad([0, 0, 0.0002], [0, 1, 0], [1, 0, 0]), b = quad([0.2, 0.2, 0.0004], [0, 0.5, 0], [0.5, 0, 0]);
    const s = soup(a, b, box);
    const pairs = findPlanePairs(s.positions, s.surface, opts).filter((p) => p.a !== 2 && p.b !== 2);
    expect(pairs).toHaveLength(1);
    const solids = new SolidIndex(s.positions, [
      { start: 0, end: 2, closed: false }, { start: 2, end: 4, closed: false }, { start: 4, end: 16, closed: true },
    ]);
    const c = classifyPair(pairs[0]!, [meta(), meta({ look: "handle" }), meta({ closed: true })], cameras, (p) => solids.inside(p));
    expect(c.class).toBe("unviewable");
  });
});

/** A closed, outward-wound box from `lo` to `hi`. */
function closedBox(lo: V, hi: V): number[] {
  const [x0, y0, z0] = lo, [x1, y1, z1] = hi;
  const dx = x1 - x0, dy = y1 - y0, dz = z1 - z0;
  return [
    ...quad([x0, y0, z0], [0, dy, 0], [dx, 0, 0]), // bottom, -z
    ...quad([x0, y0, z1], [dx, 0, 0], [0, dy, 0]), // top, +z
    ...quad([x0, y0, z0], [dx, 0, 0], [0, 0, dz]), // -y
    ...quad([x0, y1, z0], [0, 0, dz], [dx, 0, 0]), // +y
    ...quad([x0, y0, z0], [0, 0, dz], [0, dy, 0]), // -x
    ...quad([x1, y0, z0], [0, dy, 0], [0, 0, dz]), // +x
  ];
}

describe("solids", () => {
  const box = closedBox([0, 0, 0], [1, 2, 3]);
  test("a closed outward box is a solid; an open or inside-out one is not", () => {
    expect(isClosedOutward(box, null)).toBe(true);
    expect(isClosedOutward(box.slice(18), null)).toBe(false);
    const inverted: number[] = [];
    for (let t = 0; t < box.length; t += 9) inverted.push(...box.slice(t, t + 3), ...box.slice(t + 6, t + 9), ...box.slice(t + 3, t + 6));
    expect(isClosedOutward(inverted, null)).toBe(false);
  });
  test("points inside and outside a closed box", () => {
    const solids = new SolidIndex(box, [{ start: 0, end: 12, closed: true }]);
    expect(solids.inside([0.5, 1, 1.5])).toBe(true);
    expect(solids.inside([0.5, 1, 3.01])).toBe(false);
    expect(solids.inside([-0.01, 1, 1])).toBe(false);
  });
});

test("the kitchen's cameras", () => {
  const names = kitchenCameras(25, 70).map((c: CameraSpec) => c.name);
  expect(names).toEqual(["main", "inspect", "eye-view", "robot-eye"]);
});
