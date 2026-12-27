import { Matrix4, type Object3D, Vector3 } from "three";
import type { Link } from "../figures/bodies";
import { QUAD_ARM } from "../figures/quad-arm";
import { MOBILE_JAWS } from "../figures/mobile-arm";
import { hotPanFlangeNames } from "./meal_hot_carry";
import { handModel } from "./staff_hand_contacts";
import type { WrenchPadContact } from "./pour_wrench";
import {
  bodyLinkShapeIndices,
  type ContactPoint,
  type ContactSide,
  kitchenFromThree,
  type PairSelector,
  type SpatialContactWorld,
} from "./spatial_contacts";

/** The solids under cargo bails, utensil sockets, hotel-pan flanges and the exposed control knobs. */
export const GRIP_ANCHORS = ["meal_grip", "meal_grip_cook", "pinch_grip_R", "grip_R", "control_touch", ...hotPanFlangeNames] as const;
/** How far a soft hand surface (knit, rubber) may press into a handle, in metres. */
export const PAD_GIVE_M = 0.002;
/** The hand links a whole prop was exempted against before grasp contact: kept only where a grasp is not enforced. */
export const LEGACY_HAND = /finger|thumb|jaw|gripper|palm|hand|index|middle|ring|pinky|little|^arm\.pad\./i;
/** Surface gaps and penetrations within 1 µm are indistinguishable from a touch. */
export const GRASP_SURFACE_TOLERANCE_M = 1e-6;
const staffHandLinks = handModel("p50").bones.map((b) => b.name);
const workingIndex = ["index_02_R", "index_03_R"] as const;
const workingThumb = ["thumb_02_R", "thumb_03_R"] as const;
const workingLeftIndex = ["index_02_L", "index_03_L"] as const;
const workingLeftThumb = ["thumb_02_L", "thumb_03_L"] as const;
export function isCookPinchTray(prop: string | null | undefined): prop is "produce" | "beans" {
  return prop === "produce" || prop === "beans";
}
export function isCookBilateralVessel(prop: string | null | undefined): prop is "stockpot-soup" {
  return prop === "stockpot-soup";
}
const controlIndex = ["index_01_R", ...workingIndex];
const controls = new Map([
  ["water", "pasta-filler"],
  ["board-setup", "board-brush"],
  ["wash", "rinse-sprayer"],
]);
const controlProps = new Set(controls.values());
export function fixedControlFor(job: string) {
  return controls.get(job);
}
export function isFixedStaffControl(prop: string) {
  return controlProps.has(prop);
}

/** The parts of the CAD fleet a grasp needs: each robot's archetype, posed links and active hand. */
export interface GraspFleet {
  visuals: ReadonlyMap<string, { archetypeId: string; posed: ReadonlyArray<{ link: Link }> }>;
  saveWorkGrip(robotId: string): { hand: number; activeMask: number } | undefined;
}

/**
 * A worker's hand, as the solids that may hold a handle. `selectors` are the active hand's fingers and palm pad;
 * `legacy` are the links a prop was formerly exempted against wholesale.
 */
export interface GraspHand {
  kind: string;
  side?: "left" | "right";
  selectors: PairSelector[];
  legacy: string[];
}

/** pad-on-handle: an active-hand solid on a measured handle within the give. Anything else overlapping is a fault. */
export type GraspClass = "pad-on-handle" | "past-give" | "forbidden";

export interface GraspOverlap {
  worker: string;
  prop: string;
  held: boolean;
  enforced: boolean;
  kind: GraspClass;
  contact: ContactPoint;
}

export interface GraspPairAudit {
  worker: string;
  prop: string;
  enforced: boolean;
  /** Ticks this worker intended or held the prop. */
  ticks: number;
  /** Ticks with any overlap of each class. */
  overlapTicks: Record<GraspClass, number>;
  /** Deepest overlap seen of each class (a negative gap, metres); 0 when none. */
  deepest: Record<GraspClass, number>;
  /** The deepest overlap of each class, as last reported. */
  worst: Partial<Record<GraspClass, GraspOverlap>>;
}

export interface GraspOptions {
  give_m?: number;
  /** Whether a worker of this archetype (`staff` for the crew) holds by bounded contact. Default: none. */
  enforce?: (kind: string, worker: string, prop: string) => boolean;
}

interface Pair {
  worker: string;
  prop: string;
  hand: GraspHand;
  handles: readonly number[];
  enforced: boolean;
  held: boolean;
}

/**
 * Grasp contact for the meal service: which solids of which hand may meet which solids of a prop, and how deep.
 *
 * An enforced grasp replaces the old exemption of every hand link against the whole prop:
 * - the active hand's fingers and palm pad may press a measured handle by up to the give;
 * - every other solid of the worker collides with every solid of the prop, the handle's brackets and the vessel body
 *   included, whether the prop is placed (pickup and release) or carried;
 * - a carried prop is swept against its own carrier.
 *
 * A grasp that is not enforced keeps the old exemption. Either way `observe` measures every overlap between the
 * worker and the prop at the accepted poses, so nothing it allows is hidden.
 */
export class GraspContacts {
  private readonly handles = new Map<string, number[]>();
  private readonly trayHandles = new Map<string, {
    staff: number[];
    leftStaff: number[];
    carryLeftStaff: number[];
    pourLeftStaff: number[];
    robot: number[];
  }>();
  private readonly rules = new Map<string, Array<() => void>>();
  private readonly sweeps = new Map<string, () => void>();
  private pairs: Pair[] = [];
  readonly audit = new Map<string, GraspPairAudit>();
  last: GraspOverlap[] = [];
  readonly give: number;

  constructor(private readonly world: SpatialContactWorld, private readonly options: GraspOptions = {}) {
    this.give = options.give_m ?? PAD_GIVE_M;
    if (!Number.isFinite(this.give) || !(this.give > 0)) throw new Error("grasp give must be a length > 0");
  }

  /** Effective compliant give for a worker archetype: mobile-manipulator jaws are capped at 1 mm. */
  private giveFor(kind: string): number {
    return kind === "mobile-manipulator" ? Math.min(.001, this.give) : this.give;
  }

  /**
   * Measure a registered prop's handle: the solids, in its vessel frame, that hold one of its grip anchors. A prop
   * without anchors (or whose anchors lie in no solid) has no handle, and no grasp of it can be enforced.
   */
  measure(prop: string, mesh: Object3D): number[] {
    mesh.updateWorldMatrix(true, true);
    const inv = new Matrix4().copy(mesh.matrixWorld).invert(), at = new Vector3(), found = new Set<number>();
    const handles = isCookPinchTray(prop) || isCookBilateralVessel(prop)
      ? {staff: [] as number[], leftStaff: [] as number[], carryLeftStaff: [] as number[], pourLeftStaff: [] as number[], robot: [] as number[]}
      : undefined;
    for (const name of GRIP_ANCHORS) {
      const anchor = mesh.getObjectByName(name);
      if (!anchor) continue;
      anchor.getWorldPosition(at).applyMatrix4(inv);
      const shapes = this.world.solidsNear(prop, kitchenFromThree(at.x, at.y, at.z), 0).map(s => s.shape);
      for (const shape of shapes) found.add(shape);
      if (handles && (name === "meal_grip" || name === "meal_grip_cook")) {
        handles[name === "meal_grip_cook" ? "staff" : "robot"] = shapes;
      }
    }
    if (handles && isCookPinchTray(prop)) {
      const leftAnchor = mesh.getObjectByName("meal_grip_cook_left");
      if (leftAnchor) {
        leftAnchor.getWorldPosition(at).applyMatrix4(inv);
        handles.pourLeftStaff = this.world.solidsNear(prop, kitchenFromThree(at.x, at.y, at.z), 0).map(s => s.shape);
      }
      const carryLeftAnchor = mesh.getObjectByName("meal_grip_cook_carry_left");
      if (carryLeftAnchor) {
        carryLeftAnchor.getWorldPosition(at).applyMatrix4(inv);
        handles.carryLeftStaff = this.world.solidsNear(prop, kitchenFromThree(at.x, at.y, at.z), 0).map(s => s.shape);
      }
      handles.leftStaff = [...new Set([...handles.pourLeftStaff, ...handles.carryLeftStaff])].sort((a, b) => a - b);
    }
    if (handles && isCookBilateralVessel(prop)) {
      // Locate each open-loop crossbar hull from the upstream manifest grip sockets (grip_L / grip_R).
      for (const socketName of ["stockpot_manifest_grip_L", "stockpot_manifest_grip_R"] as const) {
        const marker = mesh.getObjectByName(socketName);
        if (!marker) continue;
        marker.getWorldPosition(at).applyMatrix4(inv);
        const pt = kitchenFromThree(at.x, at.y, at.z);
        const shapes = this.world.solidsNear(prop, pt, 0.0005).map(s => s.shape);
        for (const shape of shapes) found.add(shape);
        // In the pot's local kitchen frame (+X forward, +Y left, +Z up), assign +Y to the cook's left bar and -Y to right.
        if (pt[1] >= 0) handles.leftStaff.push(...shapes);
        else handles.staff.push(...shapes);
      }
      handles.leftStaff = [...new Set(handles.leftStaff)].sort((a, b) => a - b);
      handles.staff = [...new Set(handles.staff)].sort((a, b) => a - b);
    }
    const shapes = [...found].sort((a, b) => a - b);
    if (handles) this.trayHandles.set(prop, handles);
    this.handles.set(prop, shapes);
    return shapes;
  }

  handleOf(prop: string, kind?: string): readonly number[] {
    if ((isCookPinchTray(prop) || isCookBilateralVessel(prop)) && kind) {
      return this.trayHandles.get(prop)?.[kind === "staff" ? "staff" : "robot"] ?? [];
    }
    return this.handles.get(prop) ?? [];
  }

  /** Secondary left-hand cook grip shapes (produce carry/pour knobs or left stockpot crossbar). */
  handleOfLeft(prop: string, mode: "any" | "carry" | "pour" = "any"): readonly number[] {
    const entry = this.trayHandles.get(prop);
    if (!entry) return [];
    if (mode === "carry") return entry.carryLeftStaff;
    if (mode === "pour") return entry.pourLeftStaff;
    return entry.leftStaff;
  }

  /** Signed opposing thumb/index witnesses on BOTH stockpot crossbars within the compliant pad give. */
  stockpotGrips(
    worker: string,
    withinM = GRASP_SURFACE_TOLERANCE_M,
  ): { left: { index: ContactPoint; thumb: ContactPoint }; right: { index: ContactPoint; thumb: ContactPoint } } | null {
    const prop = "stockpot-soup";
    if (!this.world.hasAgent(worker) || !this.world.hasAgent(prop)) return null;
    const findSide = (
      indexLinks: readonly string[],
      thumbLinks: readonly string[],
      handle: readonly number[],
    ): { index: ContactPoint; thumb: ContactPoint } | null => {
      if (!handle.length) return null;
      const collect = (links: readonly string[]) => links
        .flatMap(link => this.world.gapsBetween({ agent: worker, link }, { agent: prop, shape: handle }, withinM))
        .filter(c => c.gap_m >= -this.give - GRASP_SURFACE_TOLERANCE_M);
      const thumbs = collect(thumbLinks);
      let best: { index: ContactPoint; thumb: ContactPoint; score: number } | null = null;
      for (const index of collect(indexLinks)) {
        for (const thumb of thumbs) {
          if (thumb.b.shape !== index.b.shape) continue;
          const dot = thumb.normal[0] * index.normal[0] + thumb.normal[1] * index.normal[1] + thumb.normal[2] * index.normal[2];
          if (dot >= -0.5) continue;
          const score = Math.max(index.gap_m, thumb.gap_m);
          if (!best || score < best.score) best = { index, thumb, score };
        }
      }
      return best ? { index: best.index, thumb: best.thumb } : null;
    };
    const left = findSide(workingLeftIndex, workingLeftThumb, this.handleOfLeft(prop));
    const right = findSide(workingIndex, workingThumb, this.handleOf(prop, "staff"));
    return left && right ? { left, right } : null;
  }

  /** Signed opposing thumb/index readings on the secondary left-hand cook knob. */
  leftPinchWitnesses(worker: string, prop: string, withinM: number, mode: "any" | "carry" | "pour" = "any"): {index: ContactPoint; thumb: ContactPoint} | null {
    if (!this.world.hasAgent(worker) || !this.world.hasAgent(prop)) return null;
    const handle = this.handleOfLeft(prop, mode);
    if (!handle.length) return null;
    const contacts = (links: readonly string[]) => links
      .flatMap(link => this.world.gapsBetween({ agent: worker, link }, { agent: prop, shape: handle }, withinM))
      .filter(c => c.gap_m >= -this.give - GRASP_SURFACE_TOLERANCE_M);
    const thumbs = contacts(workingLeftThumb);
    for (const index of contacts(workingLeftIndex)) {
      const thumb = thumbs.find(t => t.b.shape === index.b.shape &&
        t.normal[0] * index.normal[0] + t.normal[1] * index.normal[1] + t.normal[2] * index.normal[2] < -0.5);
      if (thumb) return { index, thumb };
    }
    return null;
  }

  /** Collect measured right- and left-hand pad contacts on a cook-pinch tray for wrench equilibrium checks. */
  staffPadContacts(worker: string, prop: string, withinM: number, leftMode: "any" | "carry" | "pour" = "any"): WrenchPadContact[] {
    if (!this.world.hasAgent(worker) || !this.world.hasAgent(prop)) return [];
    const out: WrenchPadContact[] = [];
    const collect = (hand: "R" | "L", links: readonly string[], shapes: readonly number[]) => {
      if (!shapes.length) return;
      for (const link of links) {
        let best: ContactPoint | undefined;
        for (const c of this.world.gapsBetween({ agent: worker, link }, { agent: prop, shape: shapes }, withinM)) {
          if (!best || c.gap_m < best.gap_m) best = c;
        }
        if (!best) continue;
        // gapsBetween({agent: worker}, {agent: prop}) normal points from prop (b) to finger (a);
        // negate so normalIntoTray points from finger pad INTO the tray steel.
        out.push({
          hand,
          link,
          point: [best.point[0], best.point[1], best.point[2]],
          normalIntoTray: [-best.normal[0], -best.normal[1], -best.normal[2]],
          gapM: best.gap_m,
        });
      }
    };
    collect("R", [...workingIndex, ...workingThumb], this.handleOf(prop, "staff"));
    collect("L", [...workingLeftIndex, ...workingLeftThumb], this.handleOfLeft(prop, leftMode));
    return out;
  }

  /** Both working digits or jaw pads must meet opposite sides of the same solid bar at the last accepted pose. */
  opposedPinch(worker: string, prop: string, fleet: GraspFleet): boolean {
    return this.pinchWitnesses(worker, prop, fleet, GRASP_SURFACE_TOLERANCE_M) !== null;
  }

  /** Signed surface readings in the kitchen frame. A positive gap is still air between lining and steel. */
  pinchWitnesses(worker: string, prop: string, fleet: GraspFleet, withinM: number): {index: ContactPoint; thumb: ContactPoint} | null {
    if (!this.world.hasAgent(worker) || !this.world.hasAgent(prop)) return null;
    const hand = this.hand(worker, fleet, prop);
    if (hand.kind !== "quad-arm" && hand.kind !== "optimus" && !(hand.kind === "staff" && isCookPinchTray(prop))) return null;
    const handle = this.handleOf(prop, hand.kind);
    if (!handle.length) return null;
    const contacts = (links: readonly string[]) => hand.selectors.filter(s => typeof s.link === "string" && links.includes(s.link))
      .flatMap(pad => this.world.gapsBetween(pad, {agent:prop,shape:handle}, withinM))
      .filter(c => c.gap_m >= -this.give-GRASP_SURFACE_TOLERANCE_M);
    const thumbLinks = hand.kind === "staff" ? workingThumb
      : [hand.kind === "quad-arm" ? QUAD_ARM.movingPad : hand.side + ".hand.thumb.ip"];
    const indexLinks = hand.kind === "staff" ? workingIndex
      : [hand.kind === "quad-arm" ? QUAD_ARM.fixedPad : hand.side + ".hand.index.pip"];
    const thumbs = contacts(thumbLinks);
    for (const index of contacts(indexLinks)) {
      const thumb = thumbs.find(t => t.b.shape === index.b.shape &&
        t.normal[0] * index.normal[0] + t.normal[1] * index.normal[1] + t.normal[2] * index.normal[2] < -0.5);
      if (thumb) return {index, thumb};
    }
    return null;
  }

  /** The hand a worker holds with now: its active side's fingers and palm pad (or its jaw pads, or both hands). */
  hand(worker: string, fleet: GraspFleet, prop?: string): GraspHand {
    const vis = fleet.visuals.get(worker);
    if (!vis) {
      const fixed = prop && isFixedStaffControl(prop);
      const pinchDigits = isCookPinchTray(prop) || isCookBilateralVessel(prop);
      return {
        kind: "staff",
        side: fixed || isCookPinchTray(prop) ? "right" : undefined,
        selectors: (fixed ? controlIndex : pinchDigits ? [...workingThumb, ...workingIndex] : staffHandLinks)
          .map((link) => ({ agent: worker, link })),
        legacy: staffHandLinks,
      };
    }
    const kind = vis.archetypeId;
    const links = new Map(vis.posed.map(({ link }) => [link.name, link]));
    const legacy = [...links.keys()].filter((name) => LEGACY_HAND.test(name));
    const pad = (link: Link | undefined, material: string): PairSelector[] => {
      if (!link) return [];
      const shape = bodyLinkShapeIndices(link, (p) => p.m === material);
      return shape.length ? [{ agent: worker, link: link.name, shape }] : [];
    };
    if (kind === "quad-arm") {
      return {
        kind,
        selectors: [QUAD_ARM.fixedPad, QUAD_ARM.movingPad].filter((n) => links.has(n)).map((link) => ({ agent: worker, link })),
        legacy,
      };
    }
    // work_grip orders the hands right, then left.
    const side = fleet.saveWorkGrip(worker)?.hand === 1 ? "left" : "right";
    if (kind === "mobile-manipulator") {
      return {kind, selectors: prop === "pasta-filler" ? pad(links.get(MOBILE_JAWS[0].finger), "rubber") : [], legacy: []};
    }
    if (kind === "g1") return { kind, side, selectors: pad(links.get(side + ".hand"), "rubber"), legacy };
    if (kind === "optimus") {
      const digits = [...links.values()].filter((l) => l.name.startsWith(side + ".hand."))
        .flatMap((l) => pad(l, "knit"));
      return { kind, side, selectors: [...digits, ...pad(links.get(side + ".wrist.yaw"), "knit")], legacy };
    }
    return { kind, selectors: [], legacy };
  }

  /**
   * Set this tick's grasp rules from the workers' intended props and the props' holders. Call once a tick after every
   * prop is registered and measured, before the contact step.
   */
  update(intent: ReadonlyMap<string, string>, holders: ReadonlyMap<string, string | null>, fleet: GraspFleet) {
    const wanted = new Map<string, { worker: string; prop: string }>();
    for (const [worker, prop] of intent) wanted.set(worker + "\u0000" + prop, { worker, prop });
    for (const [prop, holder] of holders) if (holder) wanted.set(holder + "\u0000" + prop, { worker: holder, prop });
    const keep = new Set<string>(), sweep = new Set<string>();
    this.pairs = [];
    for (const { worker, prop } of wanted.values()) {
      if (!this.world.hasAgent(prop)) continue;
      const hand = this.hand(worker, fleet, prop), handles = this.handleOf(prop, hand.kind);
      const requested = Boolean(this.options.enforce?.(hand.kind, worker, prop));
      const enforced = requested && handles.length > 0 && hand.selectors.length > 0;
      const held = holders.get(prop) === worker;
      this.pairs.push({ worker, prop, hand, handles, enforced, held });
      if (held && hand.kind === "staff" &&
          (isCookPinchTray(prop) || prop === "dry-pasta" || prop === "deep-stockpot-ladle" || prop === "stockpot-soup")) sweep.add(worker);
      if (enforced) {
        const leftHandles = hand.kind === "staff" ? this.handleOfLeft(prop) : [];
        const selectorKey = hand.selectors.map((s) =>
          [s.link ?? "", s.node ?? "", s.mount ?? "", Array.isArray(s.shape) ? s.shape.join(".") : s.shape ?? ""].join(":")
        ).join(";");
        const key = ["give", worker, prop, hand.kind, hand.side ?? "", selectorKey, handles.join(","), leftHandles.join(",")].join("|");
        keep.add(key);
        if (!this.rules.has(key)) {
          const bar = { agent: prop, shape: handles };
          const give = this.giveFor(hand.kind);
          const rules = hand.selectors.map(s => this.world.allowCompliantContact(s, bar, give));
          if (leftHandles.length) {
            const leftBar = { agent: prop, shape: leftHandles };
            for (const link of [...workingLeftThumb, ...workingLeftIndex]) {
              rules.push(this.world.allowCompliantContact({ agent: worker, link }, leftBar, give));
            }
          }
          if (hand.kind === "optimus" && (prop === "produce" || prop === "pasta-pan" || prop === "broccoli-stock" || prop === "side-lemons" || prop === "side-dressing" || prop === "dry-pasta")) {
            for (const finger of ["index.pip", "thumb.ip"]) {
              rules.push(this.world.allowSurfaceContact({agent: worker, link: hand.side + ".hand." + finger}, bar));
            }
          }
          this.rules.set(key, rules);
        }
        if (held) sweep.add(worker);
      } else if (!(requested && ((hand.kind === "g1" || hand.kind === "mobile-manipulator") && prop === "pasta-filler" ||
        hand.kind === "staff" && (isFixedStaffControl(prop) || isCookPinchTray(prop) || isCookBilateralVessel(prop))))) {
        for (const link of hand.legacy) {
          const key = ["exempt", worker, prop, link].join("|");
          keep.add(key);
          if (!this.rules.has(key)) this.rules.set(key, [this.world.allowContact({ agent: worker, link }, { agent: prop })]);
        }
      }
    }
    for (const [key, clear] of this.rules) {
      if (keep.has(key)) continue;
      for (const c of clear) c();
      this.rules.delete(key);
    }
    for (const worker of sweep) if (!this.sweeps.has(worker)) this.sweeps.set(worker, this.world.sweepCarried(worker));
    for (const [worker, stop] of this.sweeps) {
      if (sweep.has(worker)) continue;
      stop();
      this.sweeps.delete(worker);
    }
  }

  /** Signed distance and normal to the next physical face the working index can press. */
  staffIndexGap(worker: string, prop: string, withinM: number): ContactPoint | undefined {
    const handle = this.handleOf(prop);
    if (!handle.length || !this.world.hasAgent(worker)) return;
    const knob = { agent: prop, shape: handle };
    let nearest: ContactPoint | undefined;
    for (const link of workingIndex) {
      for (const c of this.world.gapsBetween({ agent: worker, link }, knob, withinM)) {
        if (!nearest || c.gap_m < nearest.gap_m) nearest = c;
      }
    }
    return nearest;
  }

  /** Require actual index compression on the knob and reject any simultaneous forbidden or excessive contact. */
  staffControlContact(worker: string, prop: string): ContactPoint | undefined {
    if (!isFixedStaffControl(prop)) return;
    let touch: ContactPoint | undefined;
    for (const sample of this.last) {
      if (sample.worker !== worker || sample.prop !== prop || !sample.enforced) continue;
      if (sample.kind !== "pad-on-handle") return;
      // The proximal skin can bear on the same knob. The working surface is the middle or distal phalanx.
      if (!workingIndex.some(link => link === sample.contact.a.link)) continue;
      if (!touch || sample.contact.gap_m < touch.gap_m) touch = sample.contact;
    }
    return touch;
  }

  /** The G1 uses its right hand and the mobile manipulator uses its left rubber jaw. */
  pastaPalmContact(worker: string): ContactPoint | undefined {
    let touch: ContactPoint | undefined;
    for (const sample of this.last) {
      if (sample.worker !== worker || sample.prop !== "pasta-filler" || !sample.enforced) continue;
      if (sample.kind !== "pad-on-handle" || (sample.contact.a.link !== "right.hand" &&
          sample.contact.a.link !== MOBILE_JAWS[0].finger)) return;
      if (!touch || sample.contact.gap_m < touch.gap_m) touch = sample.contact;
    }
    return touch;
  }

  /** Only actual compression of the working Optimus index lining can push the blue paddle from below. */
  robotRinseContact(worker: string): ContactPoint | undefined {
    let touch: ContactPoint | undefined;
    for (const sample of this.last) {
      if (sample.worker !== worker || sample.prop !== "rinse-sprayer" || !sample.enforced) continue;
      if (sample.kind !== "pad-on-handle") return;
      const c = sample.contact;
      if (c.a.link?.endsWith(".hand.index.pip") && c.normal[2] < 0 && (!touch || c.gap_m < touch.gap_m)) touch = c;
    }
    return touch;
  }

  /** Every overlap between each grasping worker and its prop at the accepted poses, classified. Call after the step. */
  observe(): GraspOverlap[] {
    const out: GraspOverlap[] = [];
    for (const p of this.pairs) {
      if (!this.world.hasAgent(p.worker) || !this.world.hasAgent(p.prop)) continue;
      const key = p.worker + "\u0000" + p.prop;
      let audit = this.audit.get(key);
      if (!audit) {
        audit = {
          worker: p.worker,
          prop: p.prop,
          enforced: p.enforced,
          ticks: 0,
          overlapTicks: { "pad-on-handle": 0, "past-give": 0, forbidden: 0 },
          deepest: { "pad-on-handle": 0, "past-give": 0, forbidden: 0 },
          worst: {},
        };
        this.audit.set(key, audit);
      }
      audit.enforced = p.enforced;
      audit.ticks++;
      const seen = new Set<GraspClass>();
      for (const contact of this.world.gapsBetween({ agent: p.worker }, { agent: p.prop }, 0)) {
        if (!(contact.gap_m < -GRASP_SURFACE_TOLERANCE_M)) continue;
        const kind = this.classify(p.hand, p.handles, p.prop, contact);
        const o: GraspOverlap = { worker: p.worker, prop: p.prop, held: p.held, enforced: p.enforced, kind, contact };
        out.push(o);
        seen.add(kind);
        if (contact.gap_m < audit.deepest[kind]) {
          audit.deepest[kind] = contact.gap_m;
          audit.worst[kind] = o;
        }
      }
      for (const kind of seen) audit.overlapTicks[kind]++;
    }
    this.last = out;
    return out;
  }

  /** An overlap between a worker's solid and a prop's: a pad on its handle within the give, past it, or anything else. */
  private classify(hand: GraspHand, handles: readonly number[], prop: string, contact: ContactPoint): GraspClass {
    const leftHandles = hand.kind === "staff" ? this.handleOfLeft(prop) : [];
    const byRightHand = hand.selectors.some((s) => covers(s, contact.a));
    const onRightHandle = contact.b.shape !== undefined && handles.includes(contact.b.shape);
    const byLeftHand = leftHandles.length > 0 && contact.a.link !== undefined &&
      (workingLeftThumb.some(l => l === contact.a.link) || workingLeftIndex.some(l => l === contact.a.link));
    const onLeftHandle = contact.b.shape !== undefined && leftHandles.includes(contact.b.shape);
    const validPair = (byRightHand && onRightHandle) || (byLeftHand && onLeftHandle);
    const give = this.giveFor(hand.kind);
    return !validPair
      ? "forbidden"
      : contact.gap_m >= -give - GRASP_SURFACE_TOLERANCE_M
      ? "pad-on-handle"
      : "past-give";
  }

  /**
   * For an enforced grasp, how deep the worker reaches into the prop where `observe` would class it a fault, at the
   * committed poses: the deepest rigid solid in it, or how far a pad is past its give (negative metres); 0 when none.
   */
  refusedDepth(worker: string, prop: string, fleet: GraspFleet): number {
    if (!this.world.hasAgent(worker) || !this.world.hasAgent(prop)) return 0;
    const hand = this.hand(worker, fleet, prop), handles = this.handleOf(prop, hand.kind);
    if (!this.options.enforce?.(hand.kind, worker, prop) || !handles.length || !hand.selectors.length) return 0;
    const give = this.giveFor(hand.kind);
    let depth = 0;
    for (const contact of this.world.gapsBetween({ agent: worker }, { agent: prop }, 0)) {
      const kind = this.classify(hand, handles, prop, contact);
      if (kind !== "pad-on-handle") depth = Math.min(depth, kind === "forbidden" ? contact.gap_m : contact.gap_m + give);
    }
    return depth;
  }

  /** Grasps whose overlaps went past the give or outside the hand and handle: what a bounded grasp would refuse. */
  faults(): GraspPairAudit[] {
    return [...this.audit.values()].filter((a) => a.deepest["past-give"] < 0 || a.deepest.forbidden < 0);
  }

  reset() {
    for (const clear of this.rules.values()) for (const c of clear) c();
    for (const stop of this.sweeps.values()) stop();
    this.rules.clear();
    this.sweeps.clear();
    this.handles.clear();
    this.trayHandles.clear();
    this.pairs = [];
    this.audit.clear();
    this.last = [];
  }
}

function covers(sel: PairSelector, side: ContactSide): boolean {
  return sel.agent === side.agent && (sel.link === undefined || sel.link === side.link) &&
    (sel.shape === undefined || side.shape !== undefined &&
        (typeof sel.shape === "number" ? sel.shape === side.shape : sel.shape.includes(side.shape)));
}
