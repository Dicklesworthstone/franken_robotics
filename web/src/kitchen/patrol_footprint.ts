/** Centre in floor coordinates, cosine and sine of yaw, and longitudinal/lateral half-extents in metres. */
export interface FloorRect {
  x: number; y: number;
  c: number; s: number;
  length: number; width: number;
}

/** Signed Euclidean gap outside, minimum separating translation inside. Normal points from B towards A. */
export function floorRectGap(a: FloorRect, b: FloorRect) {
  const dx = a.x - b.x, dy = a.y - b.y;
  const cosine = Math.abs(a.c * b.c + a.s * b.s), sine = Math.abs(a.c * b.s - a.s * b.c);
  let gap = -Infinity, nx = 0, ny = 0;
  const project = (x: number, y: number, extent: number) => {
    const delta = dx * x + dy * y, d = Math.abs(delta) - extent;
    if (d > gap) {
      const sign = delta >= 0 ? 1 : -1;
      gap = d; nx = x * sign; ny = y * sign;
    }
  };
  project(a.c, a.s, a.length + cosine * b.length + sine * b.width);
  project(-a.s, a.c, a.width + sine * b.length + cosine * b.width);
  project(b.c, b.s, b.length + cosine * a.length + sine * a.width);
  project(-b.s, b.c, b.width + sine * a.length + cosine * a.width);
  if (gap <= 0) return {gap, nx, ny};

  // A closest pair on disjoint polygons contains a vertex. Clamp each vertex into the opposite rectangle.
  let squared = Infinity;
  const cornersAgainst = (source: FloorRect, target: FloorRect, sign: number) => {
    for (const x of [-source.length, source.length]) for (const y of [-source.width, source.width]) {
      const vx = source.x - target.x + x * source.c - y * source.s;
      const vy = source.y - target.y + x * source.s + y * source.c;
      const u = target.c * vx + target.s * vy, v = -target.s * vx + target.c * vy;
      const du = u - Math.max(-target.length, Math.min(u, target.length));
      const dv = v - Math.max(-target.width, Math.min(v, target.width));
      const d2 = du * du + dv * dv;
      if (d2 < squared) {
        squared = d2;
        nx = sign * (target.c * du - target.s * dv);
        ny = sign * (target.s * du + target.c * dv);
      }
    }
  };
  cornersAgainst(a, b, 1);
  cornersAgainst(b, a, -1);
  const distance = Math.sqrt(squared);
  return distance > 0 ? {gap: distance, nx: nx / distance, ny: ny / distance} : {gap: 0, nx: 0, ny: 0};
}
