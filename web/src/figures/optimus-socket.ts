import { BufferGeometry, Euler, Float32BufferAttribute, Matrix4, Quaternion, Vector2, Vector3 } from "three";

type Triple = [number, number, number];
type Side = -1 | 1;
export type ShoulderTrim = `optimus-${"strap" | "flank"}-${"left" | "right"}`;
type Casing = "optimus-chest" | ShoulderTrim;
type Blank = { shape: "ovoid" | "pillow" | "optimus-chest"; d: Triple; p: Triple; r: Triple; sides: Side[] };

export const isShoulderTrim = (kind: string): kind is ShoulderTrim => /^optimus-(strap|flank)-(left|right)$/.test(kind);
export const shoulderDrive = { y: .325, pivotZ: .165, offset: .004, radius: .048, length: .050, running: .0015 } as const;
export const seatFloor = shoulderDrive.pivotZ - shoulderDrive.offset - shoulderDrive.length / 2 - shoulderDrive.running;

export function shoulderBlank(kind: Casing): Blank {
  if (kind === "optimus-chest") {
    return { shape: kind, d: [.228, .31, .324], p: [.006, .205, 0], r: [0, 0, 0], sides: [-1, 1] };
  }
  const side = kind.endsWith("-right") ? 1 : -1;
  if (kind.startsWith("optimus-strap")) {
    return { shape: "ovoid", d: [.119, .034, .060], p: [.004, .348, side * .100], r: [side * .36, 0, 0], sides: [side] };
  }
  return { shape: "pillow", d: [.12, .2, .03], p: [-.01, .235, side * .143], r: [0, 0, 0], sides: [side] };
}

type Plane = { normal: Vector3; offset: number };
type Vertex = { point: Vector3; normal: Vector3; uv: Vector2 };
type Face = Vertex[];
const cuttingEpsilon = 1e-11;
const distance = (plane: Plane, point: Vector3) => plane.normal.dot(point) + plane.offset;
const pointKey = (point: Vector3) => point.toArray().map(value => Math.round(value * 1e9)).join(",");
const vertexPoint = (vertex: Vertex) => vertex.point;
const interpolatePoint = (a: Vector3, b: Vector3, t: number) => a.clone().lerp(b, t);
const interpolateVertex = (a: Vertex, b: Vertex, t: number): Vertex => ({
  point: interpolatePoint(a.point, b.point, t),
  normal: interpolatePoint(a.normal, b.normal, t),
  uv: a.uv.clone().lerp(b.uv, t),
});

function crosses(a: number, b: number): boolean {
  return (a < -cuttingEpsilon && b > cuttingEpsilon) || (a > cuttingEpsilon && b < -cuttingEpsilon);
}

/** Split a convex polygon, interpolating the source finish where an edge crosses the plane. */
function splitPolygon<T>(
  polygon: T[], plane: Plane, position: (vertex: T) => Vector3, interpolate: (a: T, b: T, t: number) => T,
): [inside: T[], outside: T[]] {
  const inside: T[] = [], outside: T[] = [];
  for (let i = 0; i < polygon.length; i++) {
    const a = polygon[i]!, b = polygon[(i + 1) % polygon.length]!;
    const da = distance(plane, position(a)), db = distance(plane, position(b));
    if (da <= cuttingEpsilon) inside.push(a);
    if (da >= -cuttingEpsilon) outside.push(a);
    if (crosses(da, db)) {
      const hit = interpolate(a, b, da / (da - db));
      inside.push(hit);
      outside.push(hit);
    }
  }
  return [inside, outside];
}
const splitPoints = (points: Vector3[], plane: Plane) => splitPolygon(points, plane, point => point, interpolatePoint);

// The underside is a half polygon with vertical sides and an open top. Its apothem clears
// the full rotating barrel by 1.5 mm, including between vertices of a drawn cylinder.
const rimPlanes: Plane[] = Array.from({ length: 9 }, (_, i) => {
  const angle = Math.PI + i * Math.PI / 8;
  const normal = new Vector3(Math.cos(angle), Math.sin(angle), 0);
  return { normal, offset: -normal.y * shoulderDrive.y - shoulderDrive.radius - shoulderDrive.running };
});
const backPlane = (side: Side): Plane => ({ normal: new Vector3(0, 0, -side), offset: seatFloor });

// Outside the aperture, keep each angular sector with its own rim face. Overlapping
// full exterior half-spaces would duplicate the physical contact on a withdrawing arm.
const sectorPlanes = rimPlanes.map(({ normal }, i) => [-1, 1].map(step => {
  const neighbor = rimPlanes[(i + step + rimPlanes.length) % rimPlanes.length]!;
  const boundary = neighbor.normal.clone().sub(normal);
  return { normal: boundary, offset: -boundary.y * shoulderDrive.y };
}));

export const shoulderCollisionPieces = new WeakMap<BufferGeometry, BufferGeometry[]>();

/** Apply a change of scale to the finished CAD and its contact cells. Three transforms normals by the inverse transpose. */
export function sizeShoulderShell(geometry: BufferGeometry, size: readonly number[], nominal: readonly number[]): BufferGeometry {
  if (size.every((value, i) => value === nominal[i])) return geometry;
  const transform = new Matrix4().makeScale(size[0]! / nominal[0]!, size[1]! / nominal[1]!, size[2]! / nominal[2]!);
  for (const cell of shoulderCollisionPieces.get(geometry) ?? []) cell.applyMatrix4(transform);
  return geometry.applyMatrix4(transform);
}

/** Each blank is visible from its own centre. Its boundary triangles and the centre
 * tile it with tetrahedra, so their planar sections tile the new walls without a fill across the mouth. */
function sectionOfTetrahedron(tetrahedron: Vector3[], plane: Plane): Vector3[] {
  const section: Vector3[] = [];
  for (let i = 0; i < tetrahedron.length; i++) {
    const a = tetrahedron[i]!, da = distance(plane, a);
    if (Math.abs(da) <= cuttingEpsilon) section.push(a);
    for (let j = i + 1; j < tetrahedron.length; j++) {
      const b = tetrahedron[j]!, db = distance(plane, b);
      if (crosses(da, db)) section.push(interpolatePoint(a, b, da / (da - db)));
    }
  }
  if (section.length < 3) return [];
  const center = new Vector3();
  for (const point of section) center.add(point);
  center.divideScalar(section.length);
  const u = section[0]!.clone().sub(center).normalize(), v = plane.normal.clone().negate().cross(u);
  const angle = (point: Vector3) => Math.atan2(v.dot(point) - v.dot(center), u.dot(point) - u.dot(center));
  return section.sort((a, b) => angle(a) - angle(b));
}

function exteriorOfCutter(face: Face, cutter: Plane[]): Face[] {
  if (cutter.some(plane => face.every(vertex => distance(plane, vertex.point) > cuttingEpsilon))) return [face];
  const exterior: Face[] = [];
  let remaining = face;
  for (const plane of cutter) {
    if (remaining.length < 3) break;
    const [inside, outside] = splitPolygon(remaining, plane, vertexPoint, interpolateVertex);
    if (outside.length >= 3) exterior.push(outside);
    remaining = inside;
  }
  return exterior;
}

function addSocketWalls(faces: Face[], tetrahedron: Vector3[], cutter: Plane[]): void {
  for (const plane of cutter) {
    let wall = sectionOfTetrahedron(tetrahedron, plane);
    for (const bound of cutter) {
      if (wall.length < 3) break;
      if (bound !== plane) wall = splitPoints(wall, bound)[0];
    }
    if (wall.length >= 3) {
      const normal = plane.normal.clone().negate();
      faces.push(wall.map(point => ({ point, normal, uv: new Vector2(plane.normal.z ? point.x : point.z, point.y) })));
    }
  }
}

function contactCell(points: Vector3[], toPart: Matrix4): BufferGeometry {
  const coordinates: number[] = [], seen = new Set<string>();
  for (const point of points) {
    const key = pointKey(point);
    if (seen.has(key)) continue;
    seen.add(key);
    coordinates.push(...point.clone().applyMatrix4(toPart).toArray());
  }
  return new BufferGeometry().setAttribute("position", new Float32BufferAttribute(coordinates, 3));
}

/** Cut both the painted exterior and the contact model in the common chest frame. */
export function machineShoulderSeats(geometry: BufferGeometry, kind: Casing): BufferGeometry {
  const blank = shoulderBlank(kind);
  const toChest = new Matrix4().compose(new Vector3(...blank.p), new Quaternion().setFromEuler(new Euler(...blank.r)), new Vector3(1, 1, 1));
  const toPart = toChest.clone().invert(), center = new Vector3(...blank.p);
  const back = blank.sides.map(backPlane), cutters = back.map(plane => [plane, ...rimPlanes]);
  const positions = geometry.getAttribute("position"), normals = geometry.getAttribute("normal"), uv = geometry.getAttribute("uv");
  const vertices: Vertex[] = Array.from({ length: positions.count }, (_, i) => ({
    point: new Vector3().fromBufferAttribute(positions, i).applyMatrix4(toChest),
    normal: new Vector3().fromBufferAttribute(normals, i).transformDirection(toChest),
    uv: new Vector2(uv.getX(i), uv.getY(i)),
  }));
  // The central web is bounded by the left and right floors. Each remaining cell
  // lies outside one rim face, so its convex hull can never refill the empty socket.
  const cells: Vector3[][] = Array.from({ length: 1 + rimPlanes.length }, () => []);
  const faces: Face[] = [], index = geometry.index;
  for (let i = 0; i < (index?.count ?? positions.count); i += 3) {
    const triangle = [0, 1, 2].map(j => vertices[index?.getX(i + j) ?? i + j]!);
    const points = triangle.map(vertexPoint), tetrahedron = [center, ...points];
    let web = points;
    for (const plane of back) web = splitPoints(web, plane)[1];
    cells[0]!.push(...web);
    for (const [k, plane] of rimPlanes.entries()) {
      let sector = splitPoints(points, plane)[1];
      for (const bound of sectorPlanes[k]!) sector = splitPoints(sector, bound)[0];
      cells[k + 1]!.push(...sector);
    }
    let exterior = [triangle];
    for (const cutter of cutters) {
      if (cutter.some(plane => tetrahedron.every(point => distance(plane, point) > cuttingEpsilon))) continue;
      exterior = exterior.flatMap(face => exteriorOfCutter(face, cutter));
      addSocketWalls(faces, tetrahedron, cutter);
    }
    faces.push(...exterior);
  }
  const result = triangulateFaces(faces, toPart);
  const solids = cells.filter(points => points.length >= 4).map(points => contactCell(points, toPart))
    .filter(cell => cell.getAttribute("position").count >= 4);
  shoulderCollisionPieces.set(result, solids);
  return result;
}

/** A long clipped edge may meet the end of its neighbour's shorter edge. Split it at
 * every such point, including collinear ones, before drawing either face. */
function seamVertices(faces: Face[]): (a: Vertex, b: Vertex) => Vertex[] {
  const unique = new Map<string, Vector3>();
  for (const face of faces) for (const {point} of face) {
    const key = pointKey(point);
    if (!unique.has(key)) unique.set(key, point);
  }
  const sorted = [...unique.values()].sort((a,b) => a.x - b.x);
  const firstAtX = (x: number) => {
    let lo = 0, hi = sorted.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (sorted[mid]!.x < x) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  };
  const direction = new Vector3(), nearest = new Vector3(), offset = new Vector3();
  return (a, b) => {
    direction.subVectors(b.point, a.point);
    const lengthSquared = direction.lengthSq();
    if (lengthSquared < 1e-17) return [];
    const lowerX = Math.min(a.point.x, b.point.x) - 1e-8, upperX = Math.max(a.point.x, b.point.x) + 1e-8;
    const between: { t: number; point: Vector3 }[] = [];
    for (let i = firstAtX(lowerX); i < sorted.length && sorted[i]!.x <= upperX; i++) {
      const point = sorted[i]!, t = offset.subVectors(point, a.point).dot(direction) / lengthSquared;
      if (t <= 0 || t >= 1 || point.distanceToSquared(a.point) < 1e-17 || point.distanceToSquared(b.point) < 1e-17) continue;
      if (nearest.copy(a.point).addScaledVector(direction, t).distanceToSquared(point) < 1e-18) between.push({t, point});
    }
    return [a, ...between.sort((left, right) => left.t - right.t)
      .map(({t, point}) => ({...interpolateVertex(a, b, t), point}))];
  };
}

function triangulateFaces(faces: Face[], toPart: Matrix4): BufferGeometry {
  const edgeVertices = seamVertices(faces);
  const positions: number[] = [], normals: number[] = [], uvs: number[] = [], indices: number[] = [];
  const addVertex = (vertex: Vertex) => {
    const id = positions.length / 3;
    positions.push(...vertex.point.clone().applyMatrix4(toPart).toArray());
    normals.push(...vertex.normal.clone().transformDirection(toPart).toArray());
    uvs.push(vertex.uv.x, vertex.uv.y);
    return id;
  };
  for (const face of faces) {
    const boundary = face.flatMap((vertex, i) => edgeVertices(vertex, face[(i + 1) % face.length]!));
    if (boundary.length < 3) continue;
    if (boundary.length === 3) { indices.push(...boundary.map(addVertex)); continue; }
    // Faces are convex. A fan about the interior retains every seam segment and avoids
    // the zero-area facets a fan from a collinear boundary vertex would introduce.
    const center: Vertex = { point: new Vector3(), normal: new Vector3(), uv: new Vector2() };
    for (const vertex of boundary) {
      center.point.add(vertex.point);
      center.normal.add(vertex.normal);
      center.uv.add(vertex.uv);
    }
    center.point.divideScalar(boundary.length);
    center.uv.divideScalar(boundary.length);
    const middle = addVertex(center), edges = boundary.map(addVertex);
    for (let i = 0; i < edges.length; i++) indices.push(middle, edges[i]!, edges[(i + 1) % edges.length]!);
  }
  const result = new BufferGeometry();
  result.setAttribute("position", new Float32BufferAttribute(positions, 3));
  result.setAttribute("normal", new Float32BufferAttribute(normals, 3));
  result.setAttribute("uv", new Float32BufferAttribute(uvs, 2));
  result.setIndex(indices);
  return result;
}
