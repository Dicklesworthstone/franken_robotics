import { Box3, Mesh, Object3D, Plane, Raycaster, Triangle, Vector3 } from "three";
import type { ContactPoint } from "./spatial_contacts";

// Rated single-temperature outlet on the T&S B-0592-LF20. The kitchen uses the same
// flow disc at the soup and pasta stations. The short metering cartridge in the
// existing blue button is a modeled fitting, with assumed seat, springs and supply head.
// https://www.tsbrass.com/products/manual-faucets/pot-kettle-fillers/B-0592-LF20
const ratedKgS = 2.2 * 3.785411784 / 60, nozzleR = 0.0045, density = 1000;
const maxStroke = 0.0006, seatDiameter = 0.016, supplyPa = 345000, discharge = 0.64;
const skinSpring = 15000, returnSpring = 9000, supplyC = 18, gravity = 9.80665;
export type InletPassage = { blocked?: Uint8Array; blockedCount?: number };
type Parcel = InletPassage & { p: Vector3; v: Vector3; kg: number };
// Equal-area samples across the bore resolve partial overlap with a facet or the lid.
// Opposite pairs keep a jet exactly bisected by one straight edge half in and half out.
const bore: [number, number][] = [];
for (let i = 0; i < 24; i++) {
  const angle = Math.PI * (3 - Math.sqrt(5)) * i, r = nozzleR * Math.sqrt((i + 0.5) / 24);
  const x = r * Math.cos(angle), z = r * Math.sin(angle);
  bore.push([x, z], [-x, -z]);
}

/** Meter, flight and receiving vessel share one mass balance in kg. */
export interface PotFillReading {
  drawnKg: number;
  receivedKg: number;
  spilledKg: number;
  airborneKg: number;
  flowKgS: number;
  peakFlowKgS: number;
  valveTravelM: number;
  peakValveTravelM: number;
  supplyC: number;
}

/** The FrankenSim catalog builds a 20-sided inner wall at 95.5% of the outer radius. */
export function stockpotOpening(pot: Object3D, size: "8qt" | "20qt") {
  let body: Mesh | undefined;
  pot.traverse((node) => {
    if (
      !body && node instanceof Mesh && node.material.name === "brushed_ss304" &&
      !node.name.toLowerCase().includes("lid")
    ) body = node;
  });
  const lid = pot.getObjectByName("asset_nsf_stockpot_" + size + "_lid");
  if (!body || !lid) throw new Error("Missing catalog stockpot body or lid: " + size);
  body.geometry.computeBoundingBox();
  body.updateWorldMatrix(true, false);
  const bounds = body.geometry.boundingBox!, middle = bounds.getCenter(new Vector3());
  const mouth = body.localToWorld(middle.clone().setY(bounds.max.y));
  const floorWorld = body.localToWorld(middle.setY(bounds.min.y));
  const fixtureFloor = floorWorld.y, bottomLocal = pot.worldToLocal(floorWorld);
  const radius = (bounds.max.x - bounds.min.x) / 2;
  return {
    body,
    mouth,
    bottomLocal,
    fixtureFloor,
    radius,
    lid,
    apothem: radius * 0.955 * Math.cos(Math.PI / 20),
  };
}

/** Follow a parcel to the inner wall of the actual catalog vessel, including a displaced lid. */
export class StockpotInlet {
  private readonly mouthLocal: Vector3;
  private readonly lipLocal: Vector3;
  private readonly local = new Vector3();
  private readonly previous = new Vector3();
  private readonly direction = new Vector3();
  private readonly ray = new Raycaster();
  private readonly probe = new Vector3();
  private readonly cross = new Vector3();
  private readonly end = new Vector3();
  private readonly swept = new Box3();
  private readonly bounds = new Box3();
  private readonly lidBounds = new Box3();
  private readonly throatPlane = new Plane();
  private readonly triangle = new Triangle();
  private readonly normals: [number, number][] = [];
  constructor(
    private readonly pot: Object3D,
    private readonly opening: ReturnType<typeof stockpotOpening>,
  ) {
    this.lipLocal = pot.worldToLocal(this.opening.mouth.clone());
    this.mouthLocal = this.lipLocal.clone();
    // Measure the inner throat below the rolled lip, in the stockpot's own frame.
    const body = this.opening.body, position = body.geometry.getAttribute("position");
    const inner: Vector3[] = [];
    for (let i = 0; i < position.count; i++) {
      const p = pot.worldToLocal(body.localToWorld(new Vector3().fromBufferAttribute(position, i)));
      p.sub(this.mouthLocal);
      if (Math.abs(Math.hypot(p.x, p.z) - this.opening.radius * 0.955) < 1e-5) inner.push(p);
    }
    const throatY = Math.max(...inner.map((p) => p.y));
    const rim = inner.filter((p, i) =>
      Math.abs(p.y - throatY) < 1e-5 &&
      !inner.slice(0, i).some((q) => p.distanceToSquared(q) < 1e-12)
    ).sort((a, b) => Math.atan2(a.z, a.x) - Math.atan2(b.z, b.x));
    if (rim.length !== 20) throw new Error("Missing the 20 facets of the stockpot inner rim");
    for (let i = 0; i < rim.length; i++) {
      const a = rim[i]!,
        b = rim[(i + 1) % rim.length]!,
        dx = b.x - a.x,
        dz = b.z - a.z,
        length = Math.hypot(dx, dz);
      this.normals.push([dz / length, -dx / length]);
    }
    this.mouthLocal.y += throatY;
  }
  update() {
    this.pot.updateWorldMatrix(true, false);
    this.throatPlane.set(worldUp, -this.mouthLocal.y).applyMatrix4(this.pot.matrixWorld);
    this.pot.localToWorld(this.opening.mouth.copy(this.lipLocal));
    this.opening.fixtureFloor = this.pot.localToWorld(this.probe.copy(this.opening.bottomLocal)).y;
    if (this.opening.lid.visible) {
      this.opening.lid.updateWorldMatrix(true, true);
      this.lidBounds.setFromObject(this.opening.lid);
    }
  }
  /** Height at which a vertical stream meets the actual positioned inner rim. */
  throatHeight(x: number, z: number) {
    const { normal, constant } = this.throatPlane;
    return normal.y > 1e-8 ? -(constant + normal.x * x + normal.z * z) / normal.y : -Infinity;
  }
  /** Available radius at this point projected into the catalog's twenty-sided throat. */
  throatClearance(point: Vector3) {
    this.pot.worldToLocal(this.local.copy(point)).sub(this.mouthLocal);
    let nearest = Infinity;
    for (const [nx, nz] of this.normals) {
      nearest = Math.min(nearest, this.opening.apothem - nx * this.local.x - nz * this.local.z);
    }
    return nearest;
  }
  /** Surface below a falling piece, in the lid's actual world position. */
  lidSupportHeight(x: number, z: number, maxY: number) {
    if (!this.opening.lid.visible) return;
    const { min, max } = this.lidBounds;
    if (x < min.x || x > max.x || z < min.z || z > max.z || maxY < min.y) return;
    this.ray.set(this.probe.set(x, maxY, z), worldDown);
    this.ray.far = maxY - min.y + 1e-8;
    return this.ray.intersectObject(this.opening.lid, true)[0]?.point.y;
  }
  traceFood(from: Vector3, to: Vector3, radius: number, dt: number) {
    return this.trace({}, from, to, worldRight, worldForward, radius, false, dt);
  }
  lidBlocksStroke(from: Vector3, to: Vector3, radius: number) {
    if (!this.opening.lid.visible) return false;
    this.direction.subVectors(to, from);
    this.ray.far = this.direction.length();
    this.ray.set(from, this.ray.far ? this.direction.normalize() : worldDown);
    return this.foodHitsLid(from, radius);
  }
  /** Minimum distance from the finite segment to the original lid triangles.
   * Includes faces, ends and edges, so an indivisible bean can clip the rolled lip. */
  private foodHitsLid(from: Vector3, radius: number) {
    const ray = this.ray.ray,
      to = ray.at(this.ray.far, this.end),
      r2 = radius * radius,
      length2 = this.ray.far ** 2;
    this.swept.makeEmpty().expandByPoint(from).expandByPoint(to).expandByScalar(radius);
    let hit = false;
    this.opening.lid.traverse((node) => {
      if (hit || !(node instanceof Mesh)) return;
      const geometry = node.geometry;
      if (!geometry.boundingBox) geometry.computeBoundingBox();
      if (!this.bounds.copy(geometry.boundingBox!).applyMatrix4(node.matrixWorld).intersectsBox(this.swept)) {
        return;
      }
      const position = geometry.getAttribute("position"),
        indices = geometry.index,
        count = indices?.count ?? position.count;
      const tri = this.triangle, p = this.probe;
      const edge = (a: Vector3, b: Vector3) =>
        ray.distanceSqToSegment(a, b, p) <= r2 && p.distanceToSquared(from) <= length2;
      for (let i = 0; i < count; i += 3) {
        tri.setFromAttributeAndIndices(
          position,
          indices?.getX(i) ?? i,
          indices?.getX(i + 1) ?? i + 1,
          indices?.getX(i + 2) ?? i + 2,
        );
        tri.a.applyMatrix4(node.matrixWorld);
        tri.b.applyMatrix4(node.matrixWorld);
        tri.c.applyMatrix4(node.matrixWorld);
        if (
          ray.intersectTriangle(tri.a, tri.b, tri.c, false, p) && p.distanceToSquared(from) <= length2 ||
          tri.closestPointToPoint(from, p).distanceToSquared(from) <= r2 ||
          tri.closestPointToPoint(to, p).distanceToSquared(to) <= r2 ||
          edge(tri.a, tri.b) || edge(tri.b, tri.c) || edge(tri.c, tri.a)
        ) {
          hit = true;
          break;
        }
      }
    });
    return hit;
  }
  /** Water can divide around an edge. A piece of food enters or hits as a whole.
   * A receiver can keep misses in flight and trace them beneath its rim. */
  trace(
    passage: InletPassage,
    from: Vector3,
    to: Vector3,
    right: Vector3,
    across: Vector3,
    radius: number,
    divisible: boolean,
    dt: number,
    downstream?: "track-miss" | "lid-only",
  ) {
    this.pot.worldToLocal(this.previous.copy(from)).sub(this.mouthLocal);
    this.pot.worldToLocal(this.local.copy(to)).sub(this.mouthLocal);
    const crossed = downstream !== "lid-only" && (this.local.y <= 0 || to.y <= 0);
    const entersPlane = crossed && this.previous.y >= 0 && this.local.y <= 0;
    let end = 1;
    if (entersPlane) {
      const h = this.previous.y, chord = this.local.y - h;
      // Gravity bends the path above its chord. Project that acceleration onto the throat normal.
      const rise =
        this.pot.worldToLocal(this.probe.copy(from).addScaledVector(worldUp, gravity * dt * dt / 2))
          .sub(this.mouthLocal).y - h;
      const b = chord + rise;
      const root = Math.sqrt(Math.max(0, b * b + 4 * rise * h));
      end = Math.min(
        1,
        Math.max(0, h === 0 && b <= 0 ? 0 : b > 0 && rise > 0 ? (b + root) / (2 * rise) : 2 * h / (root - b)),
      );
    }
    const before = passage.blockedCount ?? 0;
    const point = (out: Vector3, u: number) =>
      out.copy(from).lerp(to, u).addScaledVector(worldUp, gravity * dt * dt * u * (1 - u) / 2);
    if (this.opening.lid.visible && end > 0) {
      // Split the ballistic arc so its chord deviates by at most 0.13 mm.
      const steps = Math.max(1, Math.ceil(dt * end / .01));
      for (let step = 0; step < steps; step++) {
        point(this.cross, end * step / steps);
        point(this.direction, end * (step + 1) / steps).sub(this.cross);
        this.ray.far = this.direction.length();
        if (!this.ray.far) continue;
        this.direction.normalize();
        if (!divisible) {
          this.ray.set(this.cross, this.direction);
          if (this.foodHitsLid(this.cross, radius)) return { received: 0, lost: 1, finished: true };
          continue;
        }
        for (let i = 0; i < bore.length; i++) {
          if (passage.blocked?.[i]) continue;
          const [x, z] = bore[i]!, scale = radius / nozzleR;
          this.probe.copy(this.cross).addScaledVector(right, x * scale).addScaledVector(across, z * scale);
          this.ray.set(this.probe, this.direction);
          if (!this.ray.intersectObject(this.opening.lid, true).length) continue;
          (passage.blocked ??= new Uint8Array(bore.length))[i] = 1;
          passage.blockedCount = (passage.blockedCount ?? 0) + 1;
        }
        if (passage.blockedCount === bore.length) break;
      }
    }
    const blocked = passage.blockedCount ?? 0;
    if (!crossed) {
      return { received: 0, lost: (blocked - before) / bore.length, finished: blocked === bore.length };
    }
    let received = 0;
    if (entersPlane) {
      point(this.cross, end);
      const clearance = this.throatClearance(this.cross);
      if (clearance >= radius) {
        received = 1 - blocked / bore.length;
        if (downstream === "track-miss") passage.blockedCount = bore.length;
      } else if (divisible && clearance > -radius) {
        let count = 0;
        for (let i = 0; i < bore.length; i++) {
          if (passage.blocked?.[i]) continue;
          const [x, z] = bore[i]!, scale = radius / nozzleR;
          this.probe.copy(this.cross).addScaledVector(right, x * scale).addScaledVector(across, z * scale);
          this.pot.worldToLocal(this.probe).sub(this.mouthLocal);
          if (
            this.normals.every(([nx, nz]) => nx * this.probe.x + nz * this.probe.z <= this.opening.apothem)
          ) {
            count++;
            if (downstream === "track-miss") {
              (passage.blocked ??= new Uint8Array(bore.length))[i] = 1;
              passage.blockedCount = (passage.blockedCount ?? 0) + 1;
            }
          }
        }
        received = count / bore.length;
      }
    }
    if (downstream === "track-miss") {
      // The same coarse step can cross the throat and a lid parked below it.
      // The mask already excludes every sample that went into the kettle.
      if (entersPlane && end < 1 && this.opening.lid.visible && this.remaining(passage) > 0) {
        this.trace(
          passage, point(new Vector3(), end), to, right, across, radius, divisible, dt * (1 - end), "lid-only",
        );
      }
      return {
        received, lost: Math.max(0, ((passage.blockedCount ?? 0) - before) / bore.length - received),
        finished: true,
      };
    }
    return { received, lost: 1 - before / bore.length - received, finished: true };
  }
  remaining(passage: InletPassage) {
    return 1 - (passage.blockedCount ?? 0) / bore.length;
  }
}
const worldUp = new Vector3(0, 1, 0);
const worldDown = new Vector3(0, -1, 0),
  worldRight = new Vector3(1, 0, 0),
  worldForward = new Vector3(0, 0, 1);

export class PastaPotFiller {
  private state: PotFillReading = this.empty();
  private parcels: Parcel[] = [];
  private chargeEndKg = 0;
  private wasPressed = false;
  private readonly inlet: StockpotInlet;
  private readonly capX: number;
  private readonly capRadius: number;
  private readonly tubeEnd: Vector3;
  private readonly fillAxis = new Vector3();
  private readonly normal = new Vector3();
  private readonly origin = new Vector3();
  private readonly local = new Vector3();
  private readonly previous = new Vector3();
  private readonly direction = new Vector3();
  private readonly center = new Vector3();
  private readonly before = new Vector3();
  private readonly right = new Vector3();
  private readonly across = new Vector3();
  constructor(
    pot: Object3D,
    private readonly outlet: Mesh,
    private readonly knob: Mesh,
    private readonly jet: Mesh,
  ) {
    this.inlet = new StockpotInlet(pot, stockpotOpening(pot, "8qt"));
    this.knob.geometry.computeBoundingBox();
    this.capRadius = this.knob.geometry.boundingBox!.max.x;
    this.capX = this.knob.position.x;
    this.outlet.geometry.computeBoundingBox();
    const box = this.outlet.geometry.boundingBox!;
    this.tubeEnd = box.getCenter(new Vector3());
    this.tubeEnd.y = box.min.y;
  }

  private empty(): PotFillReading {
    return {
      drawnKg: 0,
      receivedKg: 0,
      spilledKg: 0,
      airborneKg: 0,
      flowKgS: 0,
      peakFlowKgS: 0,
      valveTravelM: 0,
      peakValveTravelM: 0,
      supplyC,
    };
  }
  reset() {
    this.state = this.empty();
    this.parcels.length = 0;
    this.chargeEndKg = 0;
    this.wasPressed = false;
    this.knob.position.x = this.capX;
    this.knob.scale.x = 1;
    this.jet.visible = false;
  }
  snapshot(): PotFillReading {
    return { ...this.state };
  }
  get active() {
    return this.parcels.length > 0 || this.state.valveTravelM > 0;
  }

  /** The swept world reports overlap against the undeformed rubber surface. Axial load
   * compresses the fingertip and return spring in series. An oblique or backside miss
   * cannot open the seat; the rigid shaft is rejected by the contact observer upstream. */
  advance(dt: number, touch: ContactPoint | undefined, targetKg: number) {
    if (!Number.isFinite(dt) || dt <= 0 || !Number.isFinite(targetKg) || targetKg < 0) {
      throw new RangeError("Invalid pasta pot-filler step or target");
    }
    const s = this.state;
    this.knob.parent!.updateWorldMatrix(true, false);
    this.fillAxis.set(-1, 0, 0).transformDirection(this.knob.parent!.matrixWorld);
    const projection = touch
      ? Math.max(0, this.normal.set(touch.normal[0], touch.normal[2], -touch.normal[1]).dot(this.fillAxis))
      : 0;
    const displacement = Math.max(0, -(touch?.gap_m ?? 0)) * projection * skinSpring /
      (skinSpring + returnSpring);
    s.valveTravelM = Math.min(maxStroke, displacement);
    s.peakValveTravelM = Math.max(s.peakValveTravelM, s.valveTravelM);
    // Compress the original cap into its own rest envelope without moving the rigid shaft or its seated end.
    this.knob.position.x = this.capX + s.valveTravelM / 2;
    this.knob.scale.x = 1 - s.valveTravelM / (2 * this.capRadius);
    const area = Math.PI * seatDiameter * s.valveTravelM;
    const rate = Math.min(ratedKgS, discharge * area * Math.sqrt(2 * density * supplyPa));
    // One press meters the outstanding charge. Holding a button over a closed lid
    // cannot run the line indefinitely; releasing and pressing after uncovering it
    // can replace exactly the loss, while water still in flight counts toward the dose.
    if (rate > 0 && !this.wasPressed) {
      this.chargeEndKg = s.drawnKg + Math.max(0, targetKg - s.receivedKg - s.airborneKg);
    }
    this.wasPressed = rate > 0;
    const kg = Math.min(Math.max(0, this.chargeEndKg - s.drawnKg), rate * dt);
    s.flowKgS = kg / dt;
    s.peakFlowKgS = Math.max(s.peakFlowKgS, s.flowKgS);
    if (!kg && !this.parcels.length) {
      this.jet.visible = false;
      return;
    }
    this.outlet.updateWorldMatrix(true, false);
    this.origin.copy(this.tubeEnd).applyMatrix4(this.outlet.matrixWorld);
    this.right.set(1, 0, 0).transformDirection(this.outlet.matrixWorld);
    this.across.set(0, 0, 1).transformDirection(this.outlet.matrixWorld);
    if (kg > 0) {
      const speed = rate / (density * Math.PI * nozzleR ** 2);
      const velocity = this.direction.set(0, -1, 0).transformDirection(this.outlet.matrixWorld)
        .multiplyScalar(speed);
      this.parcels.push({ p: this.origin.clone(), v: velocity.clone(), kg, blockedCount: 0 });
      s.drawnKg += kg;
      s.airborneKg += kg;
    }
    this.inlet.update();
    let keep = 0;
    for (const parcel of this.parcels) {
      this.before.copy(parcel.p);
      parcel.p.addScaledVector(parcel.v, dt);
      parcel.p.y -= gravity * dt * dt / 2;
      parcel.v.y -= gravity * dt;
      const part = this.inlet.trace(
        parcel,
        this.before,
        parcel.p,
        this.right,
        this.across,
        nozzleR,
        true,
        dt,
      );
      s.receivedKg += parcel.kg * part.received;
      s.spilledKg += parcel.kg * part.lost;
      s.airborneKg -= parcel.kg * (part.received + part.lost);
      if (!part.finished) this.parcels[keep++] = parcel;
    }
    this.parcels.length = keep;
    if (!keep) s.airborneKg = 0;
    this.jet.visible = keep > 0;
    if (keep) {
      const leading = this.parcels[0]!.p, trailing = kg > 0 ? this.origin : this.parcels[keep - 1]!.p;
      const span = this.direction.subVectors(leading, trailing);
      this.center.copy(leading).lerp(trailing, 0.5);
      this.jet.parent!.worldToLocal(this.center);
      this.jet.position.copy(this.center);
      this.jet.scale.y = Math.max(0.002, span.length());
      if (span.lengthSq() > 1e-12) {
        this.jet.parent!.worldToLocal(this.local.copy(leading));
        this.jet.parent!.worldToLocal(this.previous.copy(trailing));
        this.jet.quaternion.setFromUnitVectors(
          this.fillAxis.set(0, 1, 0),
          this.local.sub(this.previous).normalize(),
        );
      }
    }
  }
}
