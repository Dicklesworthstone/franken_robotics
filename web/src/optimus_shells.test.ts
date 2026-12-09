import { expect, test } from "bun:test";
import { Matrix4, Mesh, Raycaster, Vector3 } from "three";
import { frames, ownPlace } from "./figures/envelope";
import { optimus } from "./figures/optimus";
import { optimusShell } from "./figures/optimus-shells";
import { shoulderBlank, shoulderCollisionPieces, type ShoulderTrim } from "./figures/optimus-socket";
import { shapeOf, solid } from "./figures/three-kit";

const sizes = {
  "optimus-chest": [0.228, 0.31, 0.324],
  "optimus-shoe": [0.19, 0.105, 0.094],
  "optimus-toe": [0.071, 0.052, 0.09],
  "optimus-strap-left": shoulderBlank("optimus-strap-left").d,
  "optimus-strap-right": shoulderBlank("optimus-strap-right").d,
  "optimus-flank-left": shoulderBlank("optimus-flank-left").d,
  "optimus-flank-right": shoulderBlank("optimus-flank-right").d,
} as const;

test("each contoured shell is closed and smoothly shaded at every level of detail", () => {
  for (const name of Object.keys(sizes) as (keyof typeof sizes)[]) {
    for (const detail of [0, 1, 2] as const) {
      const geometry = shapeOf(name, sizes[name], detail);
      const positions = geometry.getAttribute("position");
      const normals = geometry.getAttribute("normal");
      expect(geometry.getAttribute("uv").count).toBe(positions.count);
      const points = Array.from({ length: positions.count }, (_, i) => new Vector3().fromBufferAttribute(positions, i));
      const keys = points.map((p) => p.toArray().map((x) => Math.round(x * 1e7)).join(","));
      const edges = new Map<string, { count: number; direction: number }>();
      const indices = geometry.getIndex()!;
      const ab = new Vector3();
      const ac = new Vector3();
      let areaMin = Infinity;
      for (let i = 0; i < indices.count; i += 3) {
        const corners = [indices.getX(i), indices.getX(i + 1), indices.getX(i + 2)] as const;
        const a = points[corners[0]]!;
        const b = points[corners[1]]!;
        const c = points[corners[2]]!;
        areaMin = Math.min(areaMin, ab.subVectors(b, a).cross(ac.subVectors(c, a)).lengthSq());
        for (let j = 0; j < 3; j++) {
          const from = keys[corners[j]!]!;
          const to = keys[corners[(j + 1) % 3]!]!;
          const key = from < to ? `${from}/${to}` : `${to}/${from}`;
          const edge = edges.get(key) ?? { count: 0, direction: 0 };
          edge.count++;
          edge.direction += from < to ? 1 : -1;
          edges.set(key, edge);
        }
      }
      expect(areaMin).toBeGreaterThan(1e-22);
      expect([...edges.values()].every((e) => e.count === 2 && e.direction === 0)).toBe(true);
      const normal = new Vector3();
      let worstNormalError = 0;
      for (let i = 0; i < normals.count; i++) {
        worstNormalError = Math.max(worstNormalError, Math.abs(normal.fromBufferAttribute(normals, i).length() - 1));
      }
      expect(worstNormalError).toBeLessThan(1e-5);
      geometry.dispose();
    }
  }
});

test("the machined blanks scale with their normals and contact cells at every detail level", () => {
  const names: ("optimus-chest" | ShoulderTrim)[] = ["optimus-chest", "optimus-strap-left", "optimus-strap-right",
    "optimus-flank-left", "optimus-flank-right"];
  const expected = new Vector3(), actual = new Vector3();
  for (const name of names) for (const detail of [0, 1, 2] as const) {
    const nominal = sizes[name], original = shapeOf(name, nominal, detail);
    const reference = [original, ...shoulderCollisionPieces.get(original)!];
    expect(reference.length).toBeGreaterThan(1);
    for (const factors of [[.5,.5,.5], [2,2,2], [.55,1.6,1.25]] as const) {
      const scale = new Vector3(...factors);
      const shell = shapeOf(name, [nominal[0]*scale.x, nominal[1]*scale.y, nominal[2]*scale.z], detail);
      const transformed = [shell, ...shoulderCollisionPieces.get(shell)!];
      expect(transformed.length).toBe(reference.length);
      let worstPosition = 0, worstNormal = 0;
      for (const [j, piece] of transformed.entries()) {
        const src = reference[j]!.getAttribute("position"), dst = piece.getAttribute("position");
        expect(dst.count).toBe(src.count);
        for (let i=0; i<src.count; i++) worstPosition = Math.max(worstPosition,
          actual.fromBufferAttribute(dst,i).divide(scale).distanceTo(expected.fromBufferAttribute(src,i)));
      }
      const before = original.getAttribute("normal"), after = shell.getAttribute("normal");
      for (let i=0; i<before.count; i++) worstNormal = Math.max(worstNormal,
        actual.fromBufferAttribute(after,i).multiply(scale).normalize().distanceTo(expected.fromBufferAttribute(before,i)));
      expect(worstPosition).toBeLessThan(2e-8);
      expect(worstNormal).toBeLessThan(1e-7);
    }
  }
}, 12_000);

test("the ribcage curves back at the flanks and the instep falls towards the toe hinge", () => {
  const chest = new Mesh(optimusShell("optimus-chest", sizes["optimus-chest"], 2));
  const shoe = new Mesh(optimusShell("optimus-shoe", sizes["optimus-shoe"], 2));
  const ray = new Raycaster();
  function hit(mesh: Mesh, origin: Vector3, direction: Vector3) {
    ray.set(origin, direction);
    const first = ray.intersectObject(mesh, false)[0];
    if (!first) throw new Error("Expected the ray to hit the body shell");
    return first.point;
  }
  const front = (z: number) => hit(chest, new Vector3(1, 0.06, z), new Vector3(-1, 0, 0)).x;
  const breadth = (x: number, y: number) => hit(chest, new Vector3(x, y, 1), new Vector3(0, 0, -1)).z;
  const shoeTop = (x: number) => hit(shoe, new Vector3(x, 1, 0), new Vector3(0, -1, 0)).y;
  expect(front(0) - front(0.12)).toBeGreaterThan(0.02);
  // At the shoulder height the centre ray measures the motor seat. Measure the
  // upper/lower rib taper both forward and aft of the full 49.5 mm aperture.
  for (const x of [-.060,.060]) expect(breadth(x,0.08) - breadth(x,-0.11)).toBeGreaterThan(0.02);
  expect(breadth(0,0.08)).toBeCloseTo(.1345,6);
  expect(shoeTop(-0.022) - shoeTop(0.081)).toBeGreaterThan(0.045);
  chest.geometry.dispose();
  shoe.geometry.dispose();
});

test("each shoulder seat leaves the full drive radius open at all three detail levels", () => {
  const body = optimus(false);
  const waist = body.links.find(l => l.name === "waist.pitch")!;
  const casing = waist.parts.find(p => p.s === "optimus-chest")!;
  for (const detail of [0, 1, 2] as const) {
    const mesh = new Mesh(optimusShell("optimus-chest", casing.d, detail));
    const ray = new Raycaster();
    for (const name of ["left.shoulder.pitch", "right.shoulder.pitch"]) {
      const link = body.links.find(l => l.name === name)!;
      const barrel = link.parts.find(p => p.s === "cyl" && !p.fine)!;
      const side = Math.sign(link.at[2]);
      const centre = new Vector3(...link.at).add(new Vector3(...barrel.p)).sub(new Vector3(...casing.p));
      const inboardFace = side * centre.z - barrel.d[1] / 2;
      const axis = new Vector3(0, 0, -side);
      const faceDepth = (x: number, y: number) => {
        ray.set(new Vector3(x, y, side), axis);
        const hit = ray.intersectObject(mesh, false)[0];
        return hit && side * hit.point.z;
      };
      // A blind seat has a physical floor behind the motor. Its upper lip
      // opens onto the collar where the housing extends above the moulding.
      const floor = faceDepth(centre.x, centre.y);
      expect(floor).toBeDefined();
      expect(floor!).toBeGreaterThan(.08);
      expect(floor!).toBeLessThanOrEqual(inboardFace + 1e-6);
      for (const radius of [barrel.d[0] / 2, barrel.d[0]]) {
        for (let i = 0; i < 32; i++) {
          const theta = 2 * Math.PI * i / 32;
          const surface = faceDepth(centre.x + radius * Math.cos(theta), centre.y + radius * Math.sin(theta));
          if (surface !== undefined) expect(surface).toBeLessThanOrEqual(inboardFace + 1e-6);
        }
      }
    }
    mesh.geometry.dispose();
  }
});

test("the assembled Optimus keeps its curved shoes on the original sole and passive toe datums", () => {
  const robot = optimus(false);
  const torso = robot.links.find((link) => link.name === "waist.pitch")!;
  expect(torso.parts.some((part) => part.s === "optimus-chest")).toBe(true);
  const shoes = [];
  for (const side of ["left", "right"]) {
    for (const [linkName, shape] of [["ankle.roll", "optimus-shoe"], ["toe", "optimus-toe"]] as const) {
      const index = robot.links.findIndex((l) => l.name === `${side}.${linkName}`);
      const link = robot.links[index]!;
      if (linkName === "toe") {
        expect(link.passive).toBe(true);
        expect(link.at).toEqual([0.125, -0.092 + 0.022, 0]);
      }
      const part = link.parts.find((p) => p.s === shape);
      if (!part) throw new Error(`${link.name} has no ${shape}`);
      const geometry = solid(part.s, part.d);
      const positions = geometry.getAttribute("position");
      const local = ownPlace(part);
      shoes.push({ index, vertices: Array.from({ length: positions.count }, (_, i) => new Vector3().fromBufferAttribute(positions, i).applyMatrix4(local)) });
    }
  }
  const rig = frames(robot);
  const root = new Matrix4();
  let lowest = Infinity;
  let framesInContact = 0;
  for (let i = 0; i < 96; i++) {
    const world = rig.pose(robot.cycle! * i / 96, root);
    let floor = Infinity;
    for (const shoe of shoes) {
      const joint = world[shoe.index]!;
      const m = joint.elements;
      for (const p of shoe.vertices) floor = Math.min(floor, m[1]! * p.x + m[5]! * p.y + m[9]! * p.z + m[13]!);
    }
    lowest = Math.min(lowest, floor);
    if (Math.abs(floor) < 0.002) framesInContact++;
  }
  expect(lowest).toBeGreaterThan(-0.0015);
  expect(framesInContact).toBe(96);
});
