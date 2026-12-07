import { Mesh, Object3D, Raycaster, Vector3 } from "three";
import { stockpotOpening } from "./meal_pour";
import type { ContactPoint } from "./spatial_contacts";

// Rated single-temperature outlet on the T&S B-0592-LF20. The kitchen uses the same
// flow disc at the soup and pasta stations. The short metering cartridge in the
// existing blue button is a modeled fitting, with assumed seat, springs and supply head.
// https://www.tsbrass.com/products/manual-faucets/pot-kettle-fillers/B-0592-LF20
const ratedKgS = 2.2 * 3.785411784 / 60, nozzleR = 0.0045, density = 1000;
const maxStroke = 0.0006, seatDiameter = 0.016, supplyPa = 345000, discharge = 0.64;
const skinSpring = 15000, returnSpring = 9000, supplyC = 18, gravity = 9.80665;
type Parcel = { p: Vector3; v: Vector3; kg: number; blocked?: Uint8Array; blockedCount: number };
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

export class PastaPotFiller {
  private state: PotFillReading = this.empty();
  private parcels: Parcel[] = [];
  private chargeEndKg = 0;
  private wasPressed = false;
  private readonly opening;
  private readonly mouthLocal: Vector3;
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
  private readonly ray = new Raycaster();
  private readonly probe = new Vector3();
  private readonly cross = new Vector3();
  private readonly right = new Vector3();
  private readonly across = new Vector3();
  private readonly normals: [number, number][] = [];

  constructor(
    private readonly pot: Object3D,
    private readonly outlet: Mesh,
    private readonly knob: Mesh,
    private readonly jet: Mesh,
  ) {
    this.opening = stockpotOpening(pot, "8qt");
    this.mouthLocal = pot.worldToLocal(this.opening.mouth.clone());
    // The two upper rings form the rolled lip. The actual inner wall of the 8 qt
    // catalog mesh meets it 6 mm below its crown at 95.5% of the outer radius.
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
    if (rim.length !== 20) throw new Error("Missing the 20 facets of the original 8 qt inner rim");
    for (let i = 0; i < rim.length; i++) {
      const a = rim[i]!,
        b = rim[(i + 1) % rim.length]!,
        dx = b.x - a.x,
        dz = b.z - a.z,
        length = Math.hypot(dx, dz);
      this.normals.push([dz / length, -dx / length]);
    }
    this.mouthLocal.y += throatY;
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

  /** The original lid is a solid wherever the cook puts it. A hit below the inlet
   * happens after the water has entered the pot and cannot be charged to spill. */
  private strikeLid(parcel: Parcel, beforeEntry: number) {
    const direction = this.direction.subVectors(parcel.p, this.before);
    this.ray.far = direction.length() * beforeEntry;
    if (this.ray.far <= 0) return;
    direction.normalize();
    let hits = 0;
    for (let i = 0; i < bore.length; i++) {
      if (parcel.blocked?.[i]) continue;
      const [x, z] = bore[i]!;
      this.probe.copy(this.before).addScaledVector(this.right, x).addScaledVector(this.across, z);
      this.ray.set(this.probe, direction);
      if (this.ray.intersectObject(this.opening.lid, true).length) {
        (parcel.blocked ??= new Uint8Array(bore.length))[i] = 1;
        hits++;
      }
    }
    parcel.blockedCount += hits;
    const lost = parcel.kg * hits / bore.length;
    this.state.airborneKg -= lost;
    this.state.spilledKg += lost;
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
    this.pot.updateWorldMatrix(true, false);
    if (this.opening.lid.visible) this.opening.lid.updateWorldMatrix(true, true);
    let keep = 0;
    for (const parcel of this.parcels) {
      this.before.copy(parcel.p);
      this.previous.copy(this.before);
      this.pot.worldToLocal(this.previous).sub(this.mouthLocal);
      parcel.p.addScaledVector(parcel.v, dt);
      parcel.p.y -= gravity * dt * dt / 2;
      parcel.v.y -= gravity * dt;
      this.local.copy(parcel.p);
      this.pot.worldToLocal(this.local).sub(this.mouthLocal);
      const t = this.previous.y / (this.previous.y - this.local.y);
      if (this.opening.lid.visible) {
        this.strikeLid(parcel, this.local.y > 0 ? 1 : Math.max(0, Math.min(1, t)));
        if (parcel.blockedCount === bore.length) continue;
      }
      // A parcel already below the inlet (e.g. someone lifts the pot above the nozzle)
      // can only miss. The actual 20-sided rim must enclose the whole 9 mm stream.
      if (this.local.y > 0 && parcel.p.y > 0) {
        this.parcels[keep++] = parcel;
        continue;
      }
      let fraction = 0;
      if (this.previous.y >= 0 && t >= 0 && t <= 1) {
        const x = this.previous.x + t * (this.local.x - this.previous.x);
        const z = this.previous.z + t * (this.local.z - this.previous.z);
        const clearance = this.opening.apothem - Math.max(...this.normals.map(([nx, nz]) => nx * x + nz * z));
        if (clearance >= nozzleR && !parcel.blocked) fraction = 1;
        else if (clearance > -nozzleR) {
          this.cross.copy(this.before).lerp(parcel.p, t);
          let admitted = 0;
          for (let i = 0; i < bore.length; i++) {
            if (parcel.blocked?.[i]) continue;
            const [dx, dz] = bore[i]!;
            this.probe.copy(this.cross).addScaledVector(this.right, dx).addScaledVector(this.across, dz);
            this.pot.worldToLocal(this.probe).sub(this.mouthLocal);
            if (
              this.normals.every(([nx, nz]) => nx * this.probe.x + nz * this.probe.z <= this.opening.apothem)
            ) admitted++;
          }
          fraction = admitted / bore.length;
        }
      }
      s.receivedKg += parcel.kg * fraction;
      const remaining = 1 - parcel.blockedCount / bore.length;
      s.spilledKg += parcel.kg * (remaining - fraction);
      s.airborneKg -= parcel.kg * remaining;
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
