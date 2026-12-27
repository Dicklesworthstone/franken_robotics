import { BoxGeometry, Group, Mesh, MeshStandardMaterial, Object3D, Quaternion, Vector3 } from "three";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import type { KitchenMealService, MealAssignment, MealStations } from "./meal_service";
import { MealUtensil } from "./meal_utensils";
import type { LinkMotion, RigidPose } from "./spatial_contacts";

type Pot = "pasta" | "soup";
type Step =
  | "pickup"
  | "lift"
  | "above"
  | "turn"
  | "alongside"
  | "center"
  | "lower"
  | "stir"
  | "withdraw"
  | "outside"
  | "uncenter"
  | "level"
  | "return"
  | "reseat"
  | "clear"
  | "done";
const potFor = (id: MealAssignment["id"]): Pot | null =>
  id === "pasta-in" ? "pasta" : id === "broth" || id === "beans-in" ? "soup" : null;
const held = (s: Step) => s !== "pickup" && s !== "clear" && s !== "done";
const upright = (s: Step) =>
  ["turn", "alongside", "center", "lower", "stir", "withdraw", "outside", "uncenter"].includes(s);
const toThree = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const q = (p: RigidPose) => new Quaternion(...p.q);
// The stove cook takes the upper part of the 355 mm steel handle. Its end still
// projects 19 mm beyond the thumb and forefinger.
const upperGrip = (p: RigidPose) => new Vector3(0, 0.059, 0).applyQuaternion(q(p));
function palmAt(p: RigidPose) {
  const offset = upperGrip(p);
  return toThree([p.p[0] + offset.x, p.p[1] + offset.y, p.p[2] + offset.z]);
}
function shortSoupReach(s: Slot) {
  return s.active?.preset === "p05" && potFor(s.active.job) === "soup";
}
function stirringPose(s: Slot, sockets: StaffFrame["sockets"]) {
  // Sweep across the width of the burner so the right hand stays to the
  // side of the hot rim and the removable vegetable tray on its front.
  // Angle the soup handle toward the shorter cook. The bowl still follows
  // the same centre and depth, with the hand on the near side of the pot.
  const short = shortSoupReach(s);
  const pose = s.tool.heldPose({ root: { yaw: short ? s.yaw + 0.65 : s.workingYaw }, sockets }, "stir");
  // A steep working attitude keeps the palm over the opening of the deep stockpot.
  const rotation = q(pose).multiply(
    new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), short ? 0.15 : s.dipOffset),
  );
  pose.q = [rotation.x, rotation.y, rotation.z, rotation.w];
  return pose;
}
const steel = new MeshStandardMaterial({ color: 0x9ea9ac, roughness: 0.36, metalness: 0.72 });

type Slot = {
  id: string;
  tool: MealUtensil;
  support: Group;
  park: RigidPose;
  accepted: RigidPose;
  center: Vector3;
  stirCenter: Vector3;
  workingYaw: number;
  dipOffset: number;
  turnLateral: number;
  radius: number;
  rimY: number;
  stance: Vector3;
  yaw: number;
  active?: {
    worker: string;
    job: MealAssignment["id"];
    step: Step;
    frame?: StaffFrame;
    preset?: StaffFrame["preset"];
    at: number;
    target?: Vector3;
    previousAngle?: number;
    previousRadius: number;
    angleRad: number;
    tangentialM: number;
    depthM: number;
    handFoodGapM: number;
    handRimGapM: number;
  };
};

/** Separate kitchen-lab utensils remain at their own burners throughout the service. */
export class StoveStirring {
  readonly root = new Group();
  private slots: Record<Pot, Slot>;

  static async load(stations: MealStations, read?: (id: string) => Promise<Object3D>) {
    const [pasta, soup] = await Promise.all([
      MealUtensil.load("ladle", read),
      MealUtensil.load("ladle", read),
    ]);
    return new StoveStirring(stations, pasta, soup);
  }

  private constructor(stations: MealStations, pasta: MealUtensil, soup: MealUtensil) {
    const station = (pot: Pot, tool: MealUtensil) => {
      const dock = stations[pot], [x, y, z] = dock.work;
      const fwd = new Vector3(Math.cos(dock.yaw), 0, -Math.sin(dock.yaw));
      const along = new Vector3(Math.sin(dock.yaw), 0, Math.cos(dock.yaw));
      const center = new Vector3(x, z + 0.004, -y);
      // A small stainless utensil shelf cantilevers from the backsplash over the side
      // of the range. The front burner, prefetched ingredients and tipping rest stay clear.
      const place = center.clone().addScaledVector(fwd, 0.015).addScaledVector(
        along,
        pot === "pasta" ? -0.385 : 0.36,
      );
      place.y += pot === "pasta" ? 0.525 : 0.304;
      const { rack, pose } = tool.rack(place, dock.yaw);
      const support = new Group();
      support.add(rack);
      const shelf = new Mesh(new BoxGeometry(0.55, 0.012, 0.13), steel);
      shelf.name = "backsplash utensil shelf";
      shelf.quaternion.setFromAxisAngle(new Vector3(0, 1, 0), dock.yaw);
      const shoe = rack.getObjectByName("counter shoe")!.getWorldPosition(new Vector3());
      shelf.position.copy(shoe).addScaledVector(fwd, 0.218);
      shelf.position.y = place.y - 0.006;
      support.add(shelf);
      this.root.add(support, tool.mesh);
      tool.applyPose(pose);
      const id = "stove-ladle-" + pot;
      support.name = id + "-rest";
      tool.mesh.name = id;
      // Work at the open back of the soup pot, opposite the parked vegetable chute.
      const stirCenter = pot === "soup"
        ? center.clone().addScaledVector(fwd, 0.031).addScaledVector(along, 0.029)
        : center.clone();
      return {
        id,
        tool,
        support,
        park: pose,
        accepted: pose,
        center,
        stirCenter,
        workingYaw: dock.yaw + (pot === "pasta" ? -Math.PI / 2 : 1.7),
        dipOffset: pot === "pasta" ? -0.10 : 0.28,
        turnLateral: Math.sign(place.clone().sub(center).dot(along)) * 0.19,
        yaw: dock.yaw,
        radius: pot === "pasta" ? 0.1146 : 0.148,
        rimY: center.y + (pot === "pasta" ? 0.179 : 0.259),
        stance: center.clone().addScaledVector(along, pot === "pasta" ? -0.35 : 0.42).addScaledVector(
          fwd,
          -0.10,
        ),
      };
    };
    this.slots = { pasta: station("pasta", pasta), soup: station("soup", soup) };
  }

  reset() {
    for (const s of Object.values(this.slots)) {
      s.active = undefined;
      s.accepted = s.park;
      s.tool.applyPose(s.park);
    }
  }
  private state(a: MealAssignment) {
    const pot = potFor(a.id);
    if (!pot) return null;
    const s = this.slots[pot];
    if (s.active?.worker !== a.worker || s.active.job !== a.id) {
      if (s.active && s.active.step !== "done") return null;
      s.active = {
        worker: a.worker,
        job: a.id,
        step: "pickup",
        at: -Infinity,
        previousRadius: 0,
        angleRad: 0,
        tangentialM: 0,
        depthM: 0,
        handFoodGapM: Infinity,
        handRimGapM: Infinity,
      };
    }
    return { pot, s, h: s.active };
  }
  soupLadle() {
    return { tool: this.slots.soup.tool, park: this.slots.soup.park };
  }
  private surface(b: KitchenMealService, pot: Pot, s: Slot) {
    return s.center.y + 0.012 +
      Math.min(pot === "pasta" ? 0.155 : 0.236, b[pot].contentsKg / (1000 * Math.PI * s.radius ** 2));
  }
  private set(s: Slot, next: Step) {
    const h = s.active!;
    h.step = next;
    h.target = undefined;
    h.previousAngle = undefined;
  }
  plan(b: KitchenMealService, a: MealAssignment, preset?: StaffFrame["preset"]) {
    const work = this.state(a);
    if (!work) return null;
    const { pot, s, h } = work;
    if (preset) h.preset = preset;
    // The pasta rack is already above the pot. Give the shorter cook
    // clearance over the rack without reaching beyond the arm's span.
    const highRack = pot === "pasta" && h.preset === "p05";
    const shortSoup = shortSoupReach(s);
    const acrossPot = shortSoup && ["alongside", "center", "lower", "stir", "withdraw", "outside"].includes(h.step);
    const atRack = shortSoup && ["pickup", "reseat", "clear"].includes(h.step);
    const travelY = highRack
      ? Math.max(s.rimY + 0.512, palmAt(s.park).y + 0.075)
      : Math.max(s.rimY + (pot === "pasta" ? 0.632 : 0.512), palmAt(s.park).y + 0.13);
    if (!h.target) {
      const target = palmAt(s.park);
      if (h.step === "lift" || h.step === "return") target.y = travelY;
      if (h.step === "clear" || h.step === "done") {
        // Pull back from the handle. Lifting vertically catches the
        // shorter forearm on the end still projecting above the grip.
        if (highRack) target.addScaledVector(new Vector3(Math.cos(s.yaw), 0, -Math.sin(s.yaw)), -0.115);
        else target.y += 0.115;
      }
      if (
        ["above", "turn", "alongside", "center", "lower", "stir", "withdraw", "outside", "uncenter", "level"]
          .includes(h.step)
      ) {
        const pose = stirringPose(s, h.frame!.sockets);
        const low = s.tool.lowestPointFromRim(pose, new Vector3());
        const point = s.stirCenter.clone();
        const turning = ["above", "turn", "uncenter", "level"].includes(h.step);
        // At the soup station, round the outside corner of the parked tray and
        // chute before swinging the upright ladle over the clear part of the rim.
        const beside = turning || h.step === "alongside" || h.step === "outside";
        if (beside || (pot === "pasta" && h.step !== "stir")) {
          point.addScaledVector(
            new Vector3(Math.sin(s.yaw), 0, Math.cos(s.yaw)),
            beside ? s.turnLateral : -0.052,
          );
        }
        if (turning) point.addScaledVector(new Vector3(Math.cos(s.yaw), 0, -Math.sin(s.yaw)), -0.19);
        // Center the bowl's interior over the pot. The measured lowest metal reaches
        // into the stirred batch while the steel bottom and sides stay solid.
        point.y = Math.max(s.center.y + 0.018, this.surface(b, pot, s) - 0.021) - low.y;
        s.tool.pinchForWorkPoint(point, pose, target).add(palmAt(pose).sub(toThree(pose.p)));
        if (h.step !== "lower" && h.step !== "stir") {
          // After rounding the chute, the shorter cook can bring the bowl over
          // the opening with the lowest steel 45 mm above the rim.
          const overOpening = pot === "soup" && (h.step === "center" || h.step === "withdraw");
          const lowAtTarget = s.tool.socketWorld("pour_target", new Vector3()).y +
            s.tool.lowestPointFromRim(s.accepted, new Vector3()).y;
          const liftOverRim = palmAt(s.accepted).y - lowAtTarget;
          const lowPass = highRack && (h.step === "center" || h.step === "withdraw") ||
            overOpening && h.frame!.preset === "p50" || acrossPot;
          target.y = lowPass ? s.rimY + 0.045 + liftOverRim : travelY;
        }
      }
      h.target = target;
    }
    const stancePoint = s.stance.clone();
    if (shortSoup || pot === "soup" && (h.preset ?? h.frame?.preset) === "p50") {
      // The shorter reach needs 100 mm more access between the staged broth
      // carrier and the parked produce tray.
      stancePoint.addScaledVector(new Vector3(Math.sin(s.yaw), 0, Math.cos(s.yaw)), -0.100);
    } else if (pot === "soup") {
      // The empty stock measures stay on their carrier through the bean stir. Keep
      // the taller cook's tucked hand behind that bail for both soup operations.
      stancePoint.addScaledVector(new Vector3(Math.cos(s.yaw), 0, -Math.sin(s.yaw)), -0.131);
      stancePoint.addScaledVector(new Vector3(Math.sin(s.yaw), 0, Math.cos(s.yaw)), -0.022);
    }
    return {
      key: s.id + "/" + h.step,
      target: h.target.clone(),
      stancePoint,
      gesture: h.step === "stir" ? "stir" as const : "touch" as const,
      held: held(h.step),
      approachLiftM: highRack ? 0.075 : undefined,
      // Keep the arm above the stock handle at both ends of the sweep,
      // including the last few millimetres of reseating in the rack.
      torsoYawRad: acrossPot ? -35 * Math.PI / 180 : undefined,
      rightElbowSwivelRad: acrossPot || atRack ? 1
        : highRack && ["center", "lower", "stir", "withdraw"].includes(h.step)
        ? Math.PI / 3
        : undefined,
      toolId: s.id,
    };
  }
  physical(proposals: readonly StaffMotionProposal[] = []) {
    return Object.values(this.slots).flatMap((s) => {
      const h = s.active, holder = h && held(h.step) ? h.worker : null;
      const p = holder ? proposals.find((f) => f.staff_id === holder) : undefined;
      let motion: LinkMotion | undefined;
      if (p && h) {
        const to = stirringPose(s, p.sockets_to);
        const rotation = q(s.accepted).rotateTowards(q(upright(h.step) ? to : s.park), 3.4 * p.dt_s);
        to.q = [rotation.x, rotation.y, rotation.z, rotation.w];
        const off = upperGrip(to);
        to.p = [to.p[0] - off.x, to.p[1] - off.y, to.p[2] - off.z];
        motion = { from: s.accepted, to };
      }
      return [{ id: s.id, mesh: s.tool.mesh, holder, motion }, {
        id: s.id + "-rest",
        mesh: s.support,
        holder: null,
        motion: undefined,
      }];
    });
  }
  accept(id: string, pose: RigidPose) {
    const s = Object.values(this.slots).find((s) => s.id === id);
    if (!s) return false;
    s.accepted = pose;
    s.tool.applyPose(pose);
    return true;
  }
  observe(b: KitchenMealService, a: MealAssignment, f: StaffFrame): boolean | null {
    const work = this.state(a);
    if (!work) return null;
    const { pot, s, h } = work;
    if (h.worker !== f.staff_id) return false;
    if (!h.target || !Number.isFinite(f.time_s) || f.time_s <= h.at) return false;
    const elapsed = f.time_s - h.at;
    h.at = f.time_s;
    h.frame = f;
    if (f.phase !== "working") return false;
    if (h.step === "done") return true;
    const hand = toThree(f.sockets.pinch_grip_R), grip = palmAt(s.accepted);
    const atTarget = hand.distanceTo(h.target) < 0.023;
    if (h.step === "clear") {
      const free = atTarget && hand.distanceTo(grip) > 0.078;
      if (free) this.set(s, "done");
      return free;
    }
    if (hand.distanceTo(grip) > 0.021) return false;
    const aligned = (pose: RigidPose) => q(s.accepted).angleTo(q(pose)) < 0.035;
    const low = s.tool.socketWorld("pour_target", new Vector3()).add(
      s.tool.lowestPointFromRim(s.accepted, new Vector3()),
    );
    if (h.step !== "stir") {
      if (!atTarget) return false;
      switch (h.step) {
        case "pickup":
          this.set(s, "lift");
          break;
        case "lift":
          this.set(s, "above");
          break;
        case "above":
          this.set(s, "turn");
          break;
        case "turn":
          if (aligned(stirringPose(s, f.sockets)) && low.y > s.rimY + 0.025) {
            this.set(s, pot === "soup" ? "alongside" : "center");
          }
          break;
        case "alongside":
          this.set(s, "center");
          break;
        case "center":
          this.set(s, "lower");
          break;
        case "lower":
          if (low.y < this.surface(b, pot, s) && low.y > s.center.y + 0.003) this.set(s, "stir");
          break;
        case "withdraw":
          if (low.y > s.rimY + 0.025) this.set(s, pot === "soup" ? "outside" : "uncenter");
          break;
        case "outside":
          this.set(s, "uncenter");
          break;
        case "uncenter":
          this.set(s, "level");
          break;
        case "level":
          if (aligned(s.park)) this.set(s, "return");
          break;
        case "return":
          this.set(s, "reseat");
          break;
        case "reseat":
          if (grip.distanceTo(palmAt(s.park)) < 0.006 && aligned(s.park)) this.set(s, "clear");
          break;
      }
      return false;
    }
    const liquid = this.surface(b, pot, s);
    const bowl = s.tool.socketWorld("pour_target", new Vector3()),
      dx = bowl.x - s.stirCenter.x,
      dz = bowl.z - s.stirCenter.z;
    const wallRadius = Math.hypot(bowl.x - s.center.x, bowl.z - s.center.z);
    const radius = Math.hypot(dx, dz), angle = Math.atan2(dz, dx), prior = h.previousAngle;
    h.depthM = liquid - low.y;
    h.handFoodGapM = Infinity;
    h.handRimGapM = Infinity;
    // Apply the cook's real right hand capsule to the free surface and the hot upper rim.
    const palm = f.volumes.find((v) => v.capsule_id === "hand_R");
    if (!palm) {
      h.previousAngle = undefined;
      return false;
    }
    const p0 = toThree(palm.p0), p1 = toThree(palm.p1), at = new Vector3();
    // Distance to a closed solid is 1-Lipschitz. Subtracting half the sample
    // spacing bounds the entire capsule between the measured centreline points.
    const inflated = palm.radius_m + p0.distanceTo(p1) / 64;
    for (let i = 0; i <= 32; i++) {
      at.lerpVectors(p0, p1, i / 32);
      const r = Math.hypot(at.x - s.center.x, at.z - s.center.z);
      const gap = Math.hypot(Math.max(r - s.radius, 0), Math.max(at.y - liquid, 0)) - inflated;
      h.handFoodGapM = Math.min(h.handFoodGapM, gap);
      h.handRimGapM = Math.min(h.handRimGapM, Math.hypot(at.y - s.rimY, r - s.radius) - inflated);
    }
    if (
      f.gesture !== "stir" || b[pot].contentsKg <= 0 || h.depthM < 0.003 || low.y < s.center.y + 0.002 ||
      radius < 0.008 || wallRadius + 0.052 > s.radius - 0.002 || h.handFoodGapM < 0.03 ||
      h.handRimGapM < 0.002
    ) {
      h.previousAngle = undefined;
      return false;
    }
    h.previousAngle = angle;
    const meanRadius = (h.previousRadius + radius) / 2;
    h.previousRadius = radius;
    if (prior === undefined) return false;
    const angleStep = Math.atan2(Math.sin(angle - prior), Math.cos(angle - prior));
    if (Math.abs(angleStep) > Math.PI / 3 || Math.abs(angleStep) * meanRadius < 0.00010) return false;
    h.angleRad += angleStep;
    h.tangentialM += Math.abs(angleStep) * meanRadius;
    if (b.remainingWorkS(a) <= Math.max(0.30, elapsed + 1e-8)) {
      if (Math.abs(h.angleRad) >= 2 * Math.PI) this.set(s, "withdraw");
      return false;
    }
    return true;
  }
  snapshot() {
    return Object.fromEntries(
      Object.entries(this.slots).map(([id, s]) => {
        const h = s.active;
        return [
          id,
          h
            ? {
              step: h.step,
              worker: h.worker,
              turns: Math.abs(h.angleRad) / (2 * Math.PI),
              tangentialM: h.tangentialM,
              depthM: h.depthM,
              handFoodGapM: h.handFoodGapM,
              handRimGapM: h.handRimGapM,
            }
            : null,
        ];
      }),
    );
  }
}
