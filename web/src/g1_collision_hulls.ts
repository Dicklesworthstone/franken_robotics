/** The G1 bake only. Intersect supporting planes so that reducing a mesh never cuts into its surface. */
type V3 = [number, number, number];
type Plane = { n: V3; d: number };
const dot = (a: V3, b: V3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: V3, b: V3): V3 => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];

/** Welded STL positions in figure axes (x, z, -y) in, collision vertices in URDF axes (x, y, z) out. */
export function g1CollisionHull(pos: Float32Array, sole: boolean): V3[] {
  const lo: V3 = [Infinity, Infinity, Infinity], hi: V3 = [-Infinity, -Infinity, -Infinity];
  const points: V3[] = [];
  for (let i = 0; i < pos.length; i += 3) {
    const p: V3 = [pos[i]!, -pos[i + 2]!, pos[i + 1]!];
    points.push(p);
    for (const a of [0, 1, 2] as const) {
      lo[a] = Math.min(lo[a], p[a]);
      hi[a] = Math.max(hi[a], p[a]);
    }
  }
  const span = hi.map((h, a) => h - lo[a]!) as V3;
  if (!span.every((s) => Number.isFinite(s) && s > 0)) throw new Error("G1 mesh needs three finite extents");
  // Normalize before comparing bevels so a long shin gets as much detail across as along its length.
  for (const p of points) for (const a of [0, 1, 2] as const) p[a] = (p[a] - lo[a]) / span[a];
  const axes: Plane[] = [], bevels: (Plane & { depth: number })[] = [];
  for (const x of [-1, 0, 1]) for (const y of [-1, 0, 1]) for (const z of [-1, 0, 1]) {
    const n: V3 = [x, y, z];
    const order = dot(n, n);
    const corner = Math.max(x, 0) + Math.max(y, 0) + Math.max(z, 0);
    if (order === 1) axes.push({ n, d: corner });
    // On the feet trim only upper edges. The four corners of the flat tread must survive.
    if (order !== 2 || (sole && z !== 1)) continue;
    let support = -Infinity;
    for (const p of points) support = Math.max(support, dot(n, p));
    const depth = corner - support;
    if (depth > 1e-5) bevels.push({ n, d: support, depth });
  }
  // The deepest edge cuts remove the most empty volume. Six bounds plus eight cuts give at most
  // 2F - 4 = 24 vertices by Euler's formula, even on a mesh with thousands of extreme points.
  const planes = axes.concat(bevels.sort((a, b) => b.depth - a.depth).slice(0, 8));
  // Expand every support by the projected error of the weld, micron-rounded centre/size and 16-bit vertex codec.
  const pad = span.map((s) => 1e-6 / s + 0.5 / 65535);
  for (const plane of planes) plane.d += plane.n.reduce((v, x, a) => v + Math.abs(x) * pad[a]!, 0);

  const vertices: V3[] = [];
  for (let i = 2; i < planes.length; i++) for (let j = 1; j < i; j++) for (let k = 0; k < j; k++) {
    const a = planes[i]!, b = planes[j]!, c = planes[k]!;
    // Three independent planes meet in one point. The determinant is integral in these coordinates.
    const bc = cross(b.n, c.n), det = dot(a.n, bc);
    if (!det) continue;
    const ca = cross(c.n, a.n), ab = cross(a.n, b.n);
    const q = bc.map((x, axis) => (a.d * x + b.d * ca[axis]! + c.d * ab[axis]!) / det) as V3;
    if (planes.some(({ n, d }) => dot(n, q) > d + 1e-10)) continue;
    const v = q.map((x, axis) => Math.round((lo[axis]! + x * span[axis]!) * 1e9) / 1e9) as V3;
    if (!vertices.some((p) => p.every((x, axis) => x === v[axis]))) vertices.push(v);
  }
  if (vertices.length < 4 || vertices.length > 26) throw new Error(`Invalid G1 hull of ${vertices.length} points`);
  return vertices;
}
