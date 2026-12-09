import { BufferGeometry, Float32BufferAttribute, Vector3 } from "three";
import { machineShoulderSeats, shoulderBlank, sizeShoulderShell } from "./optimus-socket";

/**
 * The shoulder-to-waist moulding, instep and toe follow the visible curves in Tesla’s Gen 2 reveal and the
 * official scale-figure photographs. These sections are reconstructions. The robot’s existing link frames and
 * sole contact plane determine their metre scale.
 * https://www.youtube.com/watch?v=cpraXaw7dyc
 * https://shop.tesla.com/product/tesla-bot-action-figure
 */
export type OptimusShell = "optimus-chest" | "optimus-shoe" | "optimus-toe";
type Ring = readonly [along: number, low: number, high: number, halfWidth: number];

/** Height, rear/front reach and half-width as fractions of the chest's enclosing dimensions. */
const ribcage: readonly Ring[] = [
  [-0.500, -0.329, 0.323, 0.334], [-0.488, -0.381, 0.360, 0.377],
  [-0.459, -0.401, 0.375, 0.396], [-0.350, -0.414, 0.385, 0.404],
  [-0.196, -0.437, 0.400, 0.416], [-0.031, -0.461, 0.427, 0.436],
  [ 0.100, -0.477, 0.469, 0.463], [ 0.179, -0.485, 0.494, 0.480],
  [ 0.249, -0.490, 0.500, 0.493], [ 0.335, -0.487, 0.479, 0.500],
  [ 0.405, -0.475, 0.448, 0.497], [ 0.462, -0.453, 0.402, 0.482],
  [ 0.492, -0.419, 0.367, 0.459], [ 0.500, -0.394, 0.344, 0.434],
];

/** Forward station, sole/instep elevations and half-width. At the toe hinge both halves overlap within its flexure. */
const hindfoot: readonly Ring[] = [
  [-0.500, -0.276,  0.032, 0.090], [-0.483, -0.364,  0.181, 0.231],
  [-0.435, -0.454,  0.317, 0.351], [-0.355, -0.490,  0.417, 0.427],
  [-0.235, -0.500,  0.483, 0.461], [-0.106, -0.500,  0.500, 0.482],
  [ 0.020, -0.500,  0.405, 0.496], [ 0.155, -0.500,  0.212, 0.500],
  [ 0.285, -0.500,  0.055, 0.495], [ 0.411, -0.500, -0.031, 0.480],
  [ 0.479, -0.494, -0.057, 0.453], [ 0.500, -0.465, -0.087, 0.411],
];
const forefoot: readonly Ring[] = [
  [-0.500, -0.400, 0.352, 0.365], [-0.466, -0.466, 0.433, 0.412],
  [-0.350, -0.491, 0.489, 0.470], [-0.200, -0.500, 0.500, 0.492],
  [-0.030, -0.500, 0.449, 0.500], [ 0.136, -0.488, 0.343, 0.482],
  [ 0.268, -0.443, 0.232, 0.426], [ 0.376, -0.345, 0.124, 0.343],
  [ 0.457, -0.235, 0.031, 0.219], [ 0.495, -0.147,-0.046, 0.074],
  [ 0.500, -0.109,-0.080, 0.026],
];

const signedPower = (v: number, power: number) => Math.sign(v) * Math.pow(Math.abs(v), power);

export function optimusShell(kind: OptimusShell, size: readonly [number, number, number], detail: 0 | 1 | 2): BufferGeometry {
  const chest = kind === "optimus-chest";
  if (chest) {
    const nominal = shoulderBlank(kind).d;
    if (size.some((value,i)=>value!==nominal[i])) return sizeShoulderShell(optimusShell(kind,nominal,detail),size,nominal);
  }
  const stations = chest ? ribcage : kind === "optimus-shoe" ? hindfoot : forefoot;
  const sides = [16, 28, 52][detail]!;
  // The first and last vertex of each ring share a position and carry different texture coordinates.
  const row = sides + 1;
  const positions: number[] = [];
  const uvs: number[] = [];
  const indices: number[] = [];
  for (const [s, low, high, width] of stations) {
    for (let i = 0; i <= sides; i++) {
      const u = i / sides;
      const angle = 2 * Math.PI * u;
      const c = Math.cos(angle);
      const z = signedPower(Math.sin(angle), chest ? 0.76 : 0.96);
      if (chest) {
        const centre = (low + high) / 2;
        const x = centre + (high - centre) * signedPower(c, 0.76);
        // The white moulding dips under the front of the neck and rises towards the clavicles.
        const collar = Math.max(0, (s - 0.18) / 0.32);
        const y = s - 0.072 * collar * collar * Math.max(0, c) ** 2;
        positions.push(size[0] * x, size[1] * y, size[2] * width * z);
      } else {
        // The lower section is shallow and broad; the upper is round over the instep.
        const centre = low + 0.23 * (high - low);
        const y = c >= 0 ? centre + (high - centre) * c : centre + (centre - low) * signedPower(c, 0.39);
        positions.push(size[0] * s, size[1] * y, -size[2] * width * z);
      }
      uvs.push(u, s + 0.5);
    }
  }
  for (let r = 0; r < stations.length - 1; r++) {
    for (let i = 0; i < sides; i++) {
      const a = r * row + i;
      const b = a + row;
      indices.push(a, b, b + 1, a, b + 1, a + 1);
    }
  }
  // Duplicate the end rings for separate cap normals, and keep the UV seam smooth.
  for (const r of [0, stations.length - 1]) {
    const ring = r * row;
    const cap = positions.length / 3;
    const centre = new Vector3();
    for (let i = 0; i < sides; i++) {
      const a = 3 * (ring + i);
      const x = positions[a]!;
      const y = positions[a + 1]!;
      const z = positions[a + 2]!;
      positions.push(x, y, z);
      uvs.push((chest ? x / size[0] : y / size[1]) + 0.5, z / size[2] + 0.5);
      centre.x += x;
      centre.y += y;
      centre.z += z;
    }
    centre.multiplyScalar(1 / sides);
    const end = positions.length / 3;
    positions.push(centre.x, centre.y, centre.z);
    uvs.push(0.5, 0.5);
    for (let i = 0; i < sides; i++) {
      const a = cap + i;
      const b = cap + ((i + 1) % sides);
      if (r === 0) indices.push(end, a, b);
      else indices.push(end, b, a);
    }
  }
  const geometry = new BufferGeometry();
  geometry.setAttribute("position", new Float32BufferAttribute(positions, 3));
  geometry.setAttribute("uv", new Float32BufferAttribute(uvs, 2));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  const normals = geometry.getAttribute("normal");
  const seam = new Vector3();
  for (let r = 0; r < stations.length; r++) {
    const a = r * row;
    const b = a + sides;
    seam.set(normals.getX(a) + normals.getX(b), normals.getY(a) + normals.getY(b), normals.getZ(a) + normals.getZ(b)).normalize();
    normals.setXYZ(a, seam.x, seam.y, seam.z);
    normals.setXYZ(b, seam.x, seam.y, seam.z);
  }
  return chest ? machineShoulderSeats(geometry, "optimus-chest") : geometry;
}
