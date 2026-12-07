import { CylinderGeometry, Group, LatheGeometry, Matrix4, Mesh, MeshStandardMaterial, Object3D, Quaternion, SphereGeometry, Vector3 } from "three";
import { catalogLadleVolume as cup } from "./meal_soup_transfer";
import { ServingPan } from "./serving_pan";
import { ladleLiquidSurface, type MealUtensil } from "./meal_utensils";
import type { RigidPose } from "./spatial_contacts";

/** Cumulative soup movements, in kilograms, from the hotel into the five family bowls. */
export interface ServingLadleReading {
  component: "soup";
  ordinal: number;
  withdrawnKg: number;
  /** Drawn directly over the low rolled edge of a tipped GN. Included in withdrawnKg. */
  tippedKg?: number;
  returnedKg: number;
  landedKg: number;
  spilledKg: number;
  heldKg: number;
  airborneKg: number;
  settledKgByBowl: readonly number[];
}

export interface ServingVessels {
  source: Object3D;
  bowls: readonly Object3D[];
  obstructions?: readonly Object3D[];
}

const gravity = 9.80665, density = 1000;
const up = new Vector3(0, 1, 0);
const broth = new MeshStandardMaterial({ color: 0x984320, roughness: 0.31 });
const bead = new SphereGeometry(1, 8, 6);
type Parcel = { kg: number; mesh: Mesh; at: Vector3; velocity: Vector3; fromPan: boolean };

/** Measured from the innermost run of the actual ceramic lathe, from its floor to its lip. */
export function bowlAperture(root: Object3D) {
  const shell = root.children.find((n): n is Mesh<LatheGeometry> =>
    n instanceof Mesh && n.geometry instanceof LatheGeometry && !n.userData.liquid
  );
  if (!shell) throw new Error("Family soup bowl is missing its ceramic shell");
  const { points, segments } = shell.geometry.parameters;
  const height = Math.max(...points.map(p => p.y));
  const inside = [...points].reverse();
  const rimIndex = inside.findIndex(p => Math.abs(p.y - height) < 1e-7);
  if (rimIndex < 1) throw new Error("Family soup bowl has no open inner profile");
  const rim = inside[rimIndex]!;
  const factor = segments * Math.sin(2 * Math.PI / segments) / 2;
  let capacity = 0;
  for (let i = 1; i <= rimIndex; i++) {
    const a = inside[i - 1]!, b = inside[i]!;
    capacity += factor * (b.y - a.y) * (a.x * a.x + a.x * b.x + b.x * b.x) / 3;
  }
  return { shell, height, radius: rim.x, segments, capacityKg: density * capacity };
}

/** World rotation of the original shallow-handled stainless ladle. Its local +Z runs from hand to cup. */
export function servingOrientation(yaw: number, pitch: number, roll = 0) {
  const forward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
  const across = new Vector3().crossVectors(up, forward);
  forward.multiplyScalar(Math.cos(pitch)).addScaledVector(up, -Math.sin(pitch));
  const normal = new Vector3().crossVectors(forward, across);
  return new Quaternion().setFromRotationMatrix(new Matrix4().makeBasis(across, normal, forward))
    .multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), roll));
}

export function orientedPose(hand: RigidPose, q: Quaternion): RigidPose {
  return { p: hand.p, q: [q.x, -q.z, q.y, q.w] };
}

type Dip = { held: boolean; dip: boolean; withdraw: boolean; floor: number; level: number; stockKg: number };

export class ServingLadle {
  readonly root = new Group();
  private readonly liquid = new Mesh(new CylinderGeometry(1, 1, .0015, 12), broth);
  private readonly parcels: Parcel[] = [];
  private readonly pool: Mesh[] = [];
  private vessels?: { source: Object3D; pan: ServingPan; dishes: ReturnType<typeof bowlAperture>[] };
  private prior?: { rim: Vector3; q: Quaternion };
  private priorPan?: Matrix4;
  private lastTime = -Infinity;
  private taken = 0;
  private tipped = 0;
  private back = 0;
  private lost = 0;
  private retained = 0;
  private readonly dishes = [0, 0, 0, 0, 0];
  private captured = 0;
  private possible = 0;
  private gotWet = false;
  lastLanding?: Vector3;

  constructor(private readonly tool: MealUtensil, private readonly scene: (ordinal: number) => ServingVessels) {
    this.root.name = "soup crossing from serving ladle";
    this.liquid.name = "measured soup in serving ladle";
    this.liquid.userData.liquid = true;
    this.reset();
  }

  reset() {
    for (const p of this.parcels) {
      p.mesh.visible = false;
      this.pool.push(p.mesh);
    }
    this.parcels.length = 0;
    this.dishes.fill(0);
    this.back = this.lost = this.taken = this.tipped = this.retained = this.captured = this.possible = 0;
    this.gotWet = false;
    this.lastLanding = undefined;
    this.lastTime = -Infinity;
    this.prior = undefined;
    this.priorPan = undefined;
    this.vessels = undefined;
    this.liquid.visible = false;
  }

  get heldKg() { return this.retained; }
  get settledKgByBowl(): readonly number[] { return this.dishes; }
  get immersedKg() { return this.captured; }
  get fullAtThisPose() { return this.captured > 0 && this.captured + 1e-6 >= this.possible; }

  /** Seat the lowest point of the pressed cup 2 mm above the delivered hotel's actual floor. */
  scoopRim(at: Vector3, rotation: Quaternion) {
    const { source, pan } = this.kitchen(0);
    const { lip, hx, hz, capacityKg } = pan.mouth;
    const floor = source.localToWorld(lip.clone().addScaledVector(up, -0.004 - capacityKg / (4 * hx * hz * density)));
    const normal = up.clone().transformDirection(source.matrixWorld);
    const pose = orientedPose({ p: [0, 0, 0], q: [0, 0, 0, 1] }, rotation);
    const low = this.tool.lowestPointFromRim(pose, new Vector3(), normal);
    const gap = low.add(at).sub(floor).dot(normal);
    return at.clone().addScaledVector(normal, 0.002 - gap);
  }

  /** Roll the cup until its low rim enters the broth at the accepted pan angle. */
  scoopRoll(yaw: number, pitch: number, at: Vector3, level: number, requestedKg: number) {
    const origin = new Vector3();
    const feasible = (roll: number) => {
      const rotation = servingOrientation(yaw, pitch, roll);
      const rimHeight = this.scoopRim(at, rotation).y;
      const cupAtAngle = cup.measure(origin, rotation);
      return level - rimHeight - cupAtAngle.edge.y >= 0.003 && cupAtAngle.kg <= requestedKg;
    };
    // Choose the shallowest roll that both immerses the steel and meters this family's remaining share.
    let lo = 0, hi = Math.PI / 2;
    if (feasible(lo)) return lo;
    for (let i = 0; i < 34; i++) {
      const mid = (lo + hi) / 2;
      if (feasible(mid)) hi = mid; else lo = mid;
    }
    return hi;
  }
  reading(ordinal: number): ServingLadleReading {
    return {
      component: "soup", ordinal, withdrawnKg: this.taken, tippedKg: this.tipped, returnedKg: this.back,
      landedKg: this.dishes.reduce((a, b) => a + b, 0), spilledKg: this.lost, heldKg: this.retained,
      airborneKg: this.parcels.reduce((a, p) => a + p.kg, 0), settledKgByBowl: [...this.dishes],
    };
  }

  private kitchen(ordinal: number) {
    if (this.vessels) return this.vessels;
    const { source, bowls } = this.scene(ordinal);
    if (bowls.length !== this.dishes.length) throw new Error("Missing assigned family bowls");
    return this.vessels = { source, pan: new ServingPan(source), dishes: bowls.map(bowlAperture) };
  }
  paintPan(kg: number) { return this.kitchen(0).pan.paint(kg); }
  carriedPanDischargeKg(stockKg: number, dt: number) {
    return this.kitchen(0).pan.discharge(stockKg, dt).reduce((kg, stream) => kg + stream.kg, 0);
  }

  private overPan(world: Vector3, margin = 0) {
    const g = this.vessels!;
    const local = g.source.worldToLocal(world.clone());
    const mouth = g.pan.mouth;
    return g.source.visible && Math.abs(local.x - mouth.lip.x) < mouth.hx - margin &&
      Math.abs(local.z - mouth.lip.z) < mouth.hz - margin;
  }

  private launch(kg: number, edge: Vector3, velocity: Vector3, fromPan = false) {
    const mesh = this.pool.pop() ?? new Mesh(bead, broth);
    if (!mesh.parent) this.root.add(mesh);
    mesh.name = "airborne serving soup"; mesh.userData.liquid = true; mesh.visible = true;
    mesh.position.copy(this.root.worldToLocal(edge.clone()));
    mesh.scale.setScalar(Math.cbrt(3 * kg / (4 * Math.PI * density)));
    if (!fromPan) this.retained -= kg;
    this.parcels.push({ kg, at: edge.clone(), velocity, mesh, fromPan });
  }

  private settle(dt: number, otherKg: readonly number[]) {
    const g = this.vessels!;
    const lip = g.source.localToWorld(g.pan.mouth.lip.clone());
    const support = Math.min(g.source.getWorldPosition(new Vector3()).y,
      ...g.dishes.map(d => d.shell.getWorldPosition(new Vector3()).y));
    for (let i = this.parcels.length - 1; i >= 0; i--) {
      const p = this.parcels[i]!, old = p.at.clone();
      p.at.addScaledVector(p.velocity, dt); p.at.y -= .5 * gravity * dt * dt; p.velocity.y -= gravity * dt;
      p.mesh.position.copy(this.root.worldToLocal(p.at.clone()));
      const through = (y: number) => old.y >= y && p.at.y < y
        ? old.clone().lerp(p.at, (old.y - y) / (old.y - p.at.y)) : undefined;
      const home = through(lip.y);
      let settled = false;
      if (!p.fromPan && (home && this.overPan(home) ||
        old.y <= lip.y && old.y >= support && this.overPan(old) && this.overPan(p.at))) {
        this.back += p.kg; settled = true;
      } else for (const [j, d] of g.dishes.entries()) {
        const at = through(d.shell.localToWorld(new Vector3(0, d.height, 0)).y);
        if (!at || !d.shell.parent?.visible) continue;
        const v = d.shell.worldToLocal(at);
        const sector = 2 * Math.PI / d.segments;
        const angle = (Math.atan2(v.x, v.z) % sector + sector) % sector - sector / 2;
        if (Math.hypot(v.x, v.z) * Math.cos(angle) >= d.radius * Math.cos(sector / 2)) continue;
        const amount = Math.min(p.kg, Math.max(0, d.capacityKg - (otherKg[j] ?? 0) - this.dishes[j]!));
        this.dishes[j]! += amount; this.lost += p.kg - amount;
        if (amount > 0) this.lastLanding = d.shell.localToWorld(v);
        settled = true; break;
      }
      if (!settled && p.at.y >= support) continue;
      if (!settled) this.lost += p.kg;
      p.mesh.visible = false; this.pool.push(p.mesh); this.parcels.splice(i, 1);
    }
  }

  /** Only accepted metal poses feed the receiver. A duplicated frame cannot fill or launch a parcel twice. */
  observe(time: number, ordinal: number, state: Dip, otherKg: readonly number[]) {
    if (!Number.isFinite(time) || time <= this.lastTime) return this.reading(ordinal);
    const dt = Number.isFinite(this.lastTime) ? Math.min(.25, time - this.lastTime) : 0;
    this.lastTime = time;
    const g = this.kitchen(ordinal);
    const rim = this.tool.socketWorld("pour_target", new Vector3());
    const q = this.tool.mesh.getWorldQuaternion(new Quaternion());
    const { kg: capacity, edge } = cup.measure(rim, q);
    const prior = this.prior;
    this.prior = { rim: rim.clone(), q: q.clone() };
    g.source.updateWorldMatrix(true, false);
    const priorPan = this.priorPan;
    this.priorPan = g.source.matrixWorld.clone();
    if (dt <= 0) return this.reading(ordinal);
    this.settle(dt, otherKg);
    let available = state.stockKg;
    if (g.source.visible) for (const jet of g.pan.discharge(available, dt)) {
      if (priorPan) {
        const was = g.source.worldToLocal(jet.at.clone()).applyMatrix4(priorPan);
        jet.velocity.add(jet.at.clone().sub(was).divideScalar(dt));
      }
      available -= jet.kg;
      this.taken += jet.kg; this.tipped += jet.kg;
      this.launch(jet.kg, jet.at, jet.velocity, true);
    }
    if (this.retained > capacity + 1e-10) {
      const excess = this.retained - capacity;
      const head = Math.cbrt(excess / density);
      const flow = .67 * (2 / 3) * .032 * Math.sqrt(2 * gravity) * head ** 1.5 * density;
      // Follow the material point which is now the lowest corner at both ends of the accepted sweep.
      const old = prior ? edge.clone().sub(rim).applyQuaternion(q.clone().invert()).applyQuaternion(prior.q).add(prior.rim) : edge;
      this.launch(Math.min(excess, flow * dt), edge, edge.clone().sub(old).divideScalar(dt));
    }
    if (state.held && (state.dip || state.withdraw)) {
      const submerged = state.level - edge.y;
      const over = this.overPan(rim, .051);
      const low = rim.y - this.tool.depthBelowRim(orientedPose({ p: [0, 0, 0], q: [0, 0, 0, 1] }, q));
      this.possible = 0;
      if (over && low >= state.floor - .0007 && submerged > 0 && available > 0) {
        this.possible = Math.min(available, cup.measure(rim, q, state.level).kg);
        const flow = .55 * 3 * .0498 ** 2 * Math.min(1, submerged / .012) * Math.sqrt(2 * gravity * submerged) * density;
        this.captured = Math.min(this.possible, this.captured + flow * dt);
        this.gotWet ||= this.captured > 0;
      } else if (state.withdraw && this.gotWet && over && edge.y >= state.level) {
        const kg = Math.max(0, Math.min(available, this.captured, capacity - this.retained));
        this.taken += kg; this.retained += kg; this.captured = 0; this.gotWet = false;
      } else if (!over || !state.withdraw) {
        this.captured = 0; this.gotWet = false;
      }
    } else {
      this.captured = 0; this.possible = 0; this.gotWet = false;
    }
    if (!this.liquid.parent) this.root.add(this.liquid);
    this.liquid.visible = this.retained > 1e-6;
    if (this.liquid.visible) {
      const s = ladleLiquidSurface(this.retained / density);
      const reference = rim.clone().add(new Vector3(0, s.y, 0).applyQuaternion(q));
      this.liquid.position.copy(this.root.worldToLocal(reference));
      this.liquid.quaternion.copy(this.root.getWorldQuaternion(new Quaternion()).invert());
      this.liquid.scale.set(s.radius, 1, s.radius);
    }
    return this.reading(ordinal);
  }
}
