import { Matrix4, Mesh, Object3D, Quaternion, Vector3 } from "three";
import { KitchenCadFleet } from "./body_mesh";
import { fixtureMotion, type FixtureMotion } from "./moving_fixtures";
import { convexHull } from "./meal_traffic";
import { buildFixtureTwins } from "./world_fixture_twins";
import { projectFleetMotion, projectRobotMotion, type FleetPacket } from "./lie_fleet";
import type { KitchenStaffCrew, StaffMotionProposal, StaffPreset } from "./kitchen_staff";
import type { FloorPoint } from "./meal_service";
import { handModel } from "./staff_hand_contacts";
import { hotelPanSteelSolids } from "./meal_hot_carry";
import type { FoodCutContact, PhysicalProp } from "./meal_props";
import { ColdStockDoor } from "./cold_stock";
import { fitBroccoliCombi } from "./meal_combi";
import { GraspContacts, isCookPinchTray, isFixedStaffControl, type GraspOptions } from "./meal_grasp_contacts";
import type { WorkGripSnapshot } from "./work_grip";
import {
  type AgentProposal,
  articulatedRobotDef,
  composePose,
  type ContactPoint,
  type ContactStats,
  type FrameResolution,
  interpolatePose,
  invertPose,
  kitchenLocalPoseFromThreeMatrix,
  type LinkMotion,
  meshSolids,
  planarPose,
  poseFromThreeMatrix,
  quatAngle,
  type RigidPose,
  type SolidShape,
  SpatialContactWorld,
  staffAgentDef,
  staffProposal,
  transformPoint,
  type Vec3,
  vesselAgentDef,
} from "./spatial_contacts";

interface PosedBody {
  root: RigidPose;
  links: Record<string, RigidPose>;
  grip?: RigidPose;
  pinch?: {link: string; angles: readonly number[]};
}
interface Door {
  hazard: string;
  door: Object3D;
  angle: number;
  joint: { angle_min_rad: number; angle_max_rad?: number };
}
export interface MovingFixtures {
  doors: Door[];
  rack: Object3D;
  wetSpill?: Object3D;
  updateHazards(state: FleetPacket, dt: number, openDoors?: string[]): void;
}
interface PlacedProp {
  variant?: string;
  holder: string | null;
  offset?: RigidPose;
  knob?: {onTray: Vec3; inHand: Vec3};
  pose: RigidPose;
  motion?: LinkMotion;
  /** A pour or a hinge moves this load, not its holder's grip. */
  driven?: boolean;
  releaseBearing?: () => void;
}
/** One step's sweeps together: their work adds up, their largest turn is the step's. */
function addStats(total: ContactStats, sweep: ContactStats) {
  for (const k of ["staticPairs", "dynamicPairs", "gjkCalls", "events", "passes"] as const) total[k] += sweep[k];
  total.maxLinkRotation_rad = Math.max(total.maxLinkRotation_rad, sweep.maxLinkRotation_rad);
}
type HeldMotion = (cargo: string, worker: string, grip: LinkMotion, timeScale: number) => LinkMotion | null;
export function visibleSolids(root: Object3D, separateLid?: Object3D) {
  if (Array.isArray(root.userData.contactShapes)) return root.userData.contactShapes as SolidShape[];
  root.updateWorldMatrix(true, true);
  const inv = root.matrixWorld.clone().invert(), local = new Matrix4();
  const shapes: SolidShape[] = [];
  root.traverseVisible((node) => {
    if (!(node instanceof Mesh) || node.userData.liquid) return;
    if (separateLid?.getObjectById(node.id)) return;
    local.multiplyMatrices(inv, node.matrixWorld);
    shapes.push(...(hotelPanSteelSolids(node, local) ?? meshSolids(node, local)));
  });
  return shapes;
}
/** Fit the same local CAD pieces once for the native mover and the floor projection. */
function fixtureParts(shapes: readonly SolidShape[], rotates: boolean): FixtureMotion["parts"] {
  const parts: [number, number, number, number, number, number][] = [];
  const sheets: Vec3[][] = [];
  for (const shape of shapes) {
    if (shape.kind !== "hull") throw new Error("Expected CAD hulls for the moving kitchen fixture");
    if (shape.points.length === 3) { sheets.push(shape.points); continue; }
    const lo = [0,1,2].map(k => Math.min(...shape.points.map(p => p[k]!))) as Vec3;
    const hi = [0,1,2].map(k => Math.max(...shape.points.map(p => p[k]!))) as Vec3;
    // Preserve a caster's rim in the rolling plane. The door hardware and bevels swing in xy.
    const wheel = shape.points.length >= 16 && hi[1]-lo[1] < hi[0]-lo[0] &&
      Math.abs((hi[0]-lo[0]) - (hi[2]-lo[2])) < 1e-6;
    const axis = wheel ? 2 : 1, other = wheel ? 1 : 2;
    const hull = convexHull(shape.points.map(p => [p[0],p[axis]]));
    const depth = (lo[other]+hi[other])/2, half = Math.max(.00025, (hi[other]-lo[other])/2);
    // Project the convex part into each x interval. Keep a broad flat face as one box and
    // bisect only where a corner would project more than half a millimetre past an edge.
    const band = (left: number, right: number): void => {
      let bottom = Infinity, top = -Infinity;
      for (let i = 0; i < hull.length; i++) {
        const [x,y] = hull[i]!, [u,v] = hull[(i+1)%hull.length]!;
        if (x >= left && x <= right) { bottom = Math.min(bottom,y); top = Math.max(top,y); }
        for (const edge of [left,right]) if ((x < edge && edge < u) || (u < edge && edge < x)) {
          const at = y + (v-y)*(edge-x)/(u-x);
          bottom = Math.min(bottom,at);
          top = Math.max(top,at);
        }
      }
      const mid = (left + right)/2;
      if (right-left > .0007 && hull.length > 2) {
        for (let i = 0; i < hull.length; i++) {
          const [x,y] = hull[i]!, [u,v] = hull[(i+1)%hull.length]!;
          const dx = u-x, dy = v-y;
          const excess = dy*((dy > 0 ? right : left)-x) - dx*((dx > 0 ? bottom : top)-y);
          if (excess > .0005*Math.hypot(dx,dy)) {
            band(left,mid);
            band(mid,right);
            return;
          }
        }
      }
      const centre = (bottom+top)/2, hx = Math.max(.00025,(right-left)/2), side = Math.max(.00025,(top-bottom)/2);
      parts.push(wheel ? [mid,depth,centre,hx,half,side] : [mid,centre,depth,hx,side,half]);
    };
    band(lo[0], hi[0]);
  }
  // Thousands of loose triangles in the production hardware describe connected sheets.
  // Reuse the world's surface fit to avoid duplicate contact rows for adjacent triangles.
  if (sheets.length) {
    // The rack translates along x. The fitted pulls sweep across both axes, so their rounded
    // faces need finer cells to bound the error when viewed obliquely.
    const [twin] = buildFixtureTwins(new Map([["moving", sheets]]),
      {voxelM:rotates ? .001 : .003, minThicknessM:.0005, maxZ:Infinity});
    const boxes = twin!.boxes;
    for (let i = 0; i < boxes.length; i += 6) {
      const [x,y,z,u,v,w] = boxes.slice(i,i+6) as [number,number,number,number,number,number];
      parts.push([(x+u)/2,(y+v)/2,(z+w)/2,(u-x)/2,(v-y)/2,(w-z)/2]);
    }
  }
  return parts;
}

function upright(pos: Vector3, rotation: Quaternion) {
  const v = new Vector3(1, 0, 0).applyQuaternion(rotation);
  return planarPose(pos.x, -pos.z, Math.atan2(-v.z, v.x), pos.y);
}

/** `Object3D.updateMatrixWorld(true)` on one node, leaving its children as they are. */
function refreshOwnMatrix(node: Object3D) {
  if (node.matrixAutoUpdate) node.updateMatrix();
  if (node.matrixWorldAutoUpdate) {
    if (node.parent === null) node.matrixWorld.copy(node.matrix);
    else node.matrixWorld.multiplyMatrices(node.parent.matrixWorld, node.matrix);
  }
  node.matrixWorldNeedsUpdate = false;
}

/**
 * `cad.group.updateMatrixWorld(true)` straight after `KitchenCadFleet.sync`, without walking the robots' link trees a
 * second time. `sync` ends each robot's posing with `rigidInstances.update()`, whose `updateWorldMatrix(true, true)` on
 * the model root has just recomputed every matrix below it (and its container, the group and the scene above it) from
 * the transforms `sync` wrote, and the rest of `sync` writes nothing below a model root: a second walk gives the same
 * bits. The guides `sync` moves afterwards (rings, arrow, ribbons and triad beside each model), and the whole of a
 * robot without batched parts (whose update returns early), still need the walk.
 */
export function refreshSyncedFleet(cad: KitchenCadFleet) {
  const current = new Map<Object3D, Object3D>();
  for (const vis of cad.visuals.values()) {
    if (vis.rigidInstances.groups.length || vis.rigidInstances.articulated.length) current.set(vis.container, vis.modelRoot);
  }
  refreshOwnMatrix(cad.group);
  for (const child of cad.group.children) {
    const model = current.get(child);
    if (!model) {
      child.updateMatrixWorld(true);
      continue;
    }
    refreshOwnMatrix(child);
    for (const guide of child.children) if (guide !== model) guide.updateMatrixWorld(true);
  }
}

/** Archetypes whose grasps are held by bounded pad-on-handle contact; the rest keep the audited exemption. */
export const SERVICE_GRASP: GraspOptions = {
  enforce: (kind, _worker, prop) => kind === "quad-arm" || (kind === "g1" || kind === "mobile-manipulator") && prop === "pasta-filler" ||
    kind === "optimus" && (prop === "produce" || prop === "beans" || prop === "pasta-pan" || prop === "broccoli-stock" || prop === "side-lemons" || prop === "side-dressing" || prop === "dry-pasta" || prop === "rinse-sprayer") ||
    kind === "staff" && (isFixedStaffControl(prop) || isCookPinchTray(prop) || prop === "stockpot-soup"),
};

/** Feed accepted crew and proposed vehicle motion into a single continuous 3D contact step. */
export class ServiceContacts {
  readonly world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
  /** Door leaves sweep as kinematic agents in CCD and remain equipment in the traffic planner. */
  readonly doorIds: ReadonlySet<string>;
  last: FrameResolution | null = null;
  private bodyIdentity = new Map<string, Object3D>();
  private staffPresets = new Map<string, StaffPreset | undefined>();
  private placed = new Map<string, PlacedProp>();
  private restingCache = new Map<string, { pose: RigidPose; variant?: string; rev: number; ok: boolean }>();
  private nextGrips = new Map<string, LinkMotion & {rigidLink?: string}>();
  /** Which hand solids may hold which handle solids, and how deep; an audit of every hand-prop overlap. */
  readonly grasp: GraspContacts;
  private foodPair: FoodCutContact | null = null;
  private clearFoodContact?: () => void;
  private moving: MovingFixtures | undefined;
  private cold = new Map<string, ColdStockDoor>();
  constructor(
    model: Object3D,
    moving?: MovingFixtures,
    rich?: Object3D,
    coldFixtures?: ConstructorParameters<typeof ColdStockDoor>[0][],
    grasp: GraspOptions = SERVICE_GRASP,
  ) {
    this.grasp = new GraspContacts(this.world, grasp);
    this.moving = moving;
    const leaves = new Set(moving?.doors.map((h) => h.door));
    this.doorIds = new Set(Array.from(leaves, door => door.name));
    fitBroccoliCombi(model);
    this.world.addFixturesFromGltf(model, { skip: (n) => leaves.has(n) });
    if (rich) {
      this.world.addFixturesFromGltf(rich, {
        skip: (n) => n instanceof Mesh && n.geometry.type === "PlaneGeometry",
        fixtureId: (n) => "equipment/" + (n.name || rich.children.indexOf(n)),
      });
    }
    if (moving) {
      for (const { door } of moving.doors) {
        this.fixtureAgent(door);
        let housing = door.parent;
        while (housing?.parent && housing.parent !== model) housing = housing.parent;
        if (housing && housing !== model) {
          const pivot = door.getWorldPosition(new Vector3());
          // Only the axial bearing and its jamb can meet the leaf throughout its rated travel.
          this.world.allowHingeMount({ agent: door.name }, housing.name, {
            pivot: [pivot.x, -pivot.z],
            radius_m: 0.10,
          });
        }
        const fixture = coldFixtures?.find((f) =>
          f.fixture_id.startsWith("walkin-") &&
          "fx_" + f.fixture_id.replaceAll("-", "_") + "_cam_door" === door.name
        );
        if (fixture) {
          this.cold.set(
            fixture.fixture_id.includes("cooler") ? "cooler" : "freezer",
            new ColdStockDoor(fixture, door),
          );
        }
      }
    }
  }
  canCollect(station: string, mesh: Object3D | undefined) {
    const door = this.cold.get(station);
    return !door || Boolean(mesh && door.canWithdraw(mesh));
  }
  /** Angle from the physical seal after the last continuous collision step. */
  applianceDoors() {
    const travel = (hazard: string) => {
      const h = this.moving?.doors.find((door) => door.hazard === hazard);
      return h ? Math.abs(h.angle - h.joint.angle_min_rad) : null;
    };
    return { cooler: travel("walkin_door"), freezer: travel("freezer_door"),
      combi: travel("combi_door"), holding: travel("warmer_door") };
  }
  applianceHeat() {
    // At 0.005 rad the free edge of the 0.8 m door is within 4 mm of the seal.
    // Read the angle accepted by CCD, including a door held open against a cook or pan.
    const sealed = (id: string) => {
      const hinge = this.moving?.doors.find((h) => h.hazard === id);
      return Boolean(hinge && Math.abs(hinge.angle - hinge.joint.angle_min_rad) <= 0.005);
    };
    return { steamOn: sealed("combi_door"), holdingOn: sealed("warmer_door") };
  }
  cargoMotion(id: string) {
    return this.placed.get(id)?.motion;
  }
  setCuttingPair(pair: FoodCutContact | null) {
    if (this.foodPair === pair) return;
    this.clearFoodContact?.();
    this.foodPair = pair;
    this.clearFoodContact = pair
      ? this.world.allowCompliantContact(
        { agent: "prep-knife", link: "body", shape: pair.bladeShapes },
        { fixture: "vessel:produce", node: "body", shape: pair.foodShapes },
        pair.depthM,
      )
      : undefined;
  }
  bladeTouch(worker: string) {
    const pair = this.foodPair;
    if (!pair) return undefined;
    const touches = this.last?.agents.get(worker)?.touches.filter((c) =>
      c.compliant && !c.penetrating && c.a.agent === "prep-knife" && c.a.link === "body" &&
      c.b.fixture === "vessel:produce" && c.b.node === "body" &&
      c.a.shape !== undefined && pair.bladeShapes.includes(c.a.shape) &&
      c.b.shape !== undefined && pair.foodShapes.includes(c.b.shape)
    );
    return touches?.reduce<typeof touches[number] | undefined>(
      (lowest, contact) => !lowest || contact.gap_m < lowest.gap_m ? contact : lowest,
      undefined,
    );
  }
  supportsPlacement(cargo: string, worker: string, fixture: string, toleranceM = .002) {
    const name = fixture.startsWith("vessel:") ? fixture : "fx_" + fixture.replaceAll("-", "_");
    const load = this.placed.get(cargo);
    if (!load || load.holder !== worker || !this.world.hasFixture(name)) return false;
    // Rejected sweeps can record a collision on the shelf while the accepted
    // hand is still above it. Only the carried object's final pose bears weight.
    return this.world.restingSupport(cargo, load.pose, name, toleranceM, 0.88) !== null;
  }
  supportsResting(cargo: string, fixture: string, toleranceM = .002) {
    const name = fixture.startsWith("vessel:") ? fixture : "fx_" + fixture.replaceAll("-", "_");
    const load = this.placed.get(cargo);
    if (!load || !this.world.hasFixture(name)) return false;
    const key = `${cargo}|${name}|${toleranceM}`;
    const rev = this.world.fixtureRevision;
    const cached = this.restingCache.get(key);
    if (
      cached &&
      cached.rev === rev &&
      cached.variant === load.variant &&
      cached.pose.p[0] === load.pose.p[0] &&
      cached.pose.p[1] === load.pose.p[1] &&
      cached.pose.p[2] === load.pose.p[2] &&
      cached.pose.q[0] === load.pose.q[0] &&
      cached.pose.q[1] === load.pose.q[1] &&
      cached.pose.q[2] === load.pose.q[2] &&
      cached.pose.q[3] === load.pose.q[3]
    ) {
      return cached.ok;
    }
    const ok = this.world.restingSupport(cargo, load.pose, name, toleranceM, 0.88) !== null;
    this.restingCache.set(key, {
      pose: { p: [load.pose.p[0], load.pose.p[1], load.pose.p[2]], q: [load.pose.q[0], load.pose.q[1], load.pose.q[2], load.pose.q[3]] },
      variant: load.variant,
      rev,
      ok,
    });
    return ok;
  }
  private readonly moverGeometry = new WeakMap<Object3D, { shapes: SolidShape[]; parts?: FixtureMotion["parts"] }>();
  private fixtureAgent(node: Object3D) {
    const shapes = visibleSolids(node);
    // Keep the solids already measured for the scene. Only a patrol with an active mover
    // needs the native fit, and each mover keeps that local geometry through reactivation.
    if (!this.moverGeometry.has(node)) this.moverGeometry.set(node, { shapes });
    this.world.registerAgent({
      id: node.name,
      kind: "kinematic",
      authority: "yield",
      links: [{ id: "body", shapes }],
    });
  }
  reset() {
    this.setCuttingPair(null);
    for (const [id, p] of this.placed) { p.releaseBearing?.(); this.world.removeAgent(id); }
    const agents = new Set<string>([
      ...this.last?.agents.keys() ?? [],
      ...this.bodyIdentity.keys(),
      ...this.staffPresets.keys(),
    ]);
    for (const id of agents) {
      if (!this.moving?.doors.some((h) => h.door.name === id)) this.world.removeAgent(id);
    }
    this.grasp.reset();
    this.placed.clear();
    this.restingCache.clear();
    this.bodyIdentity.clear();
    this.staffPresets.clear();
    this.nextGrips.clear();
    this.last = null;
  }
  private fixtures(state: FleetPacket, dt: number, openDoors: string[], proposals: AgentProposal[]) {
    const moving = this.moving;
    if (!moving) return () => {};
    // Start the first sweep at the parked rack, not one frame down the aisle or at the scene origin.
    if (!moving.rack.visible && state.hazards.speedrack_aisle) {
      moving.updateHazards(state, 0, openDoors);
    }
    const nodes = [
      ...moving.doors.map((h) => h.door),
      moving.rack,
      ...moving.wetSpill ? [moving.wetSpill] : [],
    ];
    const deployment = moving.rack.userData.deployment ?? 0;
    for (const node of nodes) node.updateWorldMatrix(true, false);
    const before = nodes.map((n) => ({
      pos: n.position.clone(),
      q: n.quaternion.clone(),
      visible: n.visible,
      pose: kitchenLocalPoseFromThreeMatrix(n.matrixWorld),
    }));
    const angles = moving.doors.map((h) => h.angle);
    moving.updateHazards(state, dt, openDoors);
    nodes.forEach((node, i) => {
      if (!node.visible) {
        if (this.world.hasAgent(node.name)) this.world.removeAgent(node.name);
        return;
      }
      if (!this.world.hasAgent(node.name)) this.fixtureAgent(node);
      node.updateWorldMatrix(true, true);
      const to = kitchenLocalPoseFromThreeMatrix(node.matrixWorld),
        from = before[i]!.visible ? before[i]!.pose : to;
      proposals.push({ id: node.name, root: { from, to }, links: { body: { from, to } } });
    });
    return () => {
      nodes.forEach((node, i) => {
        const fraction = this.last?.agents.get(node.name)?.fraction ?? 1;
        if (fraction === 1) return;
        const prev = before[i]!;
        node.position.lerp(prev.pos, 1 - fraction);
        node.quaternion.slerp(prev.q, 1 - fraction);
        const hinge = moving.doors[i];
        if (hinge) hinge.angle = angles[i]! + fraction * (hinge.angle - angles[i]!);
        if (node === moving.rack) {
          node.userData.deployment = deployment + fraction * (node.userData.deployment - deployment);
        }
        node.updateWorldMatrix(true, true);
      });
      if (state.moving_fixtures) {
        // Only publish what the CCD solver actually allowed. Withdrawal continues after the toggle goes off.
        for (const [i, node] of nodes.entries()) {
          const hinge = moving.doors[i];
          const rack = node === moving.rack;
          if (!node.visible || (!rack && hinge?.hazard !== "walkin_door" && hinge?.hazard !== "combi_door")) continue;
          const previous = rack ? deployment : angles[i]!;
          const current = rack ? node.userData.deployment : hinge!.angle;
          const active = rack ? state.hazards.speedrack_aisle :
            hinge!.hazard === "walkin_door" ? state.hazards.walkin_door : state.hazards.combi_door;
          const closed = rack ? 0 : hinge!.joint.angle_min_rad;
          if (!active && !rack && Math.abs(current - closed) < 1e-9 && Math.abs(previous - closed) < 1e-9) continue;
          // Keep the accepted sweep for this tick but never forecast past a known obstruction.
          const stopped = (this.last?.agents.get(node.name)?.fraction ?? 1) < 1;
          const goal = stopped ? current : active ? (rack ? 1 : hinge!.joint.angle_max_rad ?? current) : closed;
          const id = rack ? "hazard-speedrack-aisle" :
            hinge!.hazard === "walkin_door" ? "hazard-walkin-door" : "hazard-combi-door";
          const end = kitchenLocalPoseFromThreeMatrix(node.matrixWorld);
          const geometry = this.moverGeometry.get(node)!;
          geometry.parts ??= fixtureParts(geometry.shapes, !rack);
          state.moving_fixtures.push(fixtureMotion(id, geometry.parts, before[i]!.pose, end, previous, current, goal));
        }
      }
    };
  }
  /** `current`: every matrix under `cad.group` already stands for the transforms it holds now. */
  private robots(cad: KitchenCadFleet, packet: FleetPacket, intent: ReadonlyMap<string, string>, current = false) {
    if (!current) cad.group.updateMatrixWorld(true);
    const result = new Map<string, PosedBody>();
    for (const r of packet.robots) {
      const v = cad.visuals.get(r.id);
      if (!v) continue;
      if (this.bodyIdentity.get(r.id) !== v.modelRoot) {
        this.world.registerAgent(articulatedRobotDef(r.id, v.posed.map(p => p.link)));
        this.bodyIdentity.set(r.id, v.modelRoot);
      }
      const links: Record<string, RigidPose> = {};
      for (const { link, node } of v.posed) links[link.name] = poseFromThreeMatrix(node.matrixWorld);
      const pos = new Vector3(), rot = new Quaternion();
      let grip: RigidPose | undefined;
      let pinch: PosedBody["pinch"];
      if (cad.readToolFrame(r.id, pos, rot)) {
        // Preserve all three wrist rotations at a rigid pinch so the vessel follows its two contact surfaces.
        const cargo = intent.get(r.id);
        if (r.archetype_id === "quad-arm" || r.archetype_id === "optimus" &&
          (cargo === "produce" || cargo === "beans" || cargo === "pasta-pan" || cargo === "broccoli-stock" || cargo === "side-lemons" || cargo === "side-dressing" || cargo === "dry-pasta")) {
          grip = { p: [pos.x, -pos.z, pos.y], q: [rot.x, -rot.z, rot.y, rot.w] };
          pinch = v.workGrip?.pinchConfiguration();
        } else grip = upright(pos, rot);
      }
      result.set(r.id, {
        root: poseFromThreeMatrix(v.modelRoot.matrixWorld),
        links,
        grip, pinch,
      });
    }
    return result;
  }
  private props(
    physical: PhysicalProp[],
    proposals: AgentProposal[],
    intent: Map<string, string>,
    cad: KitchenCadFleet,
    supportedMotion?: HeldMotion,
    scale?: ReadonlyMap<string, number>,
  ) {
    const visible = new Set(physical.map((p) => p.id));
    for (const id of this.placed.keys()) {
      if (!visible.has(id)) {
        this.placed.get(id)?.releaseBearing?.();
        this.world.removeAgent(id);
        this.placed.delete(id);
      }
    }
    for (const p of physical) {
      let placed = this.placed.get(p.id);
      if (p.movableLid || p.fittedLid || p.separateLid) p.mesh.updateWorldMatrix(true, false);
      const current = kitchenLocalPoseFromThreeMatrix(p.mesh.matrixWorld);
      if (!placed || placed.variant !== p.variant) {
        if (placed) { placed.releaseBearing?.(); this.world.removeAgent(p.id); }
        this.world.registerAgent(vesselAgentDef(p.id, [0, 0, 0], visibleSolids(p.mesh, p.separateLid)));
        this.grasp.measure(p.id, p.mesh);
        placed = { variant: p.variant, holder: null, pose: current };
        if (p.rinsePaddle) {
          this.world.setAgentPose(p.id, current);
          // Only the steel inside the spindle's 13 mm bearing is mated. The rest of
          // the pipe, every finger and every nearby vessel still sweeps against the paddle.
          placed.releaseBearing = this.world.allowHingeMount({agent:p.id}, "vessel:rinse-supply", p.rinsePaddle.bearing()).undo;
        } else if (p.movableLid) this.world.setAgentPose(p.id, current);
        else this.world.detachVessel(p.id, current);
        this.placed.set(p.id, placed);
      }
      if (p.movableLid) {
        // A retry must start at the last admitted pose, never at the proposed new location.
        if (!proposals.some(proposal => proposal.id === p.id)) {
          const root = p.movableLid.motion(current);
          proposals.push({ id:p.id, root, links:{ body:root } });
        }
        continue;
      }
      if (p.rinsePaddle) {
        // Each shortened articulated trial reuses the same start and end of this hinge's step.
        if (!proposals.some(proposal => proposal.id === p.id)) {
          const root = p.rinsePaddle.motion();
          proposals.push({id:p.id, root, links:{body:root}});
        }
        continue;
      }
      if (!p.holder) {
        const changed = current.p.some((v, i) => Math.abs(v - placed.pose.p[i]!) > 1e-7) ||
          Math.abs(current.q.reduce((sum, v, i) => sum + v * placed.pose.q[i]!, 0)) < 1 - 1e-9;
        if (placed.holder || changed) this.world.detachVessel(p.id, current);
        placed.holder = null;
        placed.offset = undefined;
        placed.knob = undefined;
        placed.motion = undefined;
        placed.pose = current;
        continue;
      }
      const proposal = proposals.find((q) => q.id === p.holder), grip = this.nextGrips.get(p.holder);
      if (!proposal || !grip) continue;
      const hand = proposal.links.hand_R;
      if (placed.holder !== p.holder || !placed.offset) {
        placed.offset = composePose(invertPose(grip.from), placed.pose);
        placed.knob = undefined;
        if (p.id === "beans" && hand && this.staffPresets.has(p.holder)) {
          const anchor = p.mesh.getObjectByName("meal_grip_cook");
          if (anchor) {
            const local = p.mesh.worldToLocal(anchor.getWorldPosition(new Vector3()));
            const onTray: Vec3 = [local.x, -local.z, local.y];
            const inHand = transformPoint(invertPose(hand.from), transformPoint(placed.pose, onTray));
            placed.knob = {onTray, inHand};
          }
        }
        placed.holder = p.holder;
      }
      const fraction = scale?.get(p.holder) ?? 1;
      // Staff props are already regenerated from the shortened staff pose. A robot's explicitly
      // driven prop still starts at the accepted steel and must shorten with its carrier.
      const driven = p.motion && fraction < 1 && cad.visuals.has(p.holder)
        ? interpolatePose({from: placed.pose, to: p.motion.to}, fraction)
        : p.motion?.to;
      const commanded = driven ?? supportedMotion?.(p.id, p.holder, grip, fraction)?.to;
      placed.driven = Boolean(commanded);
      // The wrist may have moved in the native solver since the last scene
      // sweep. Include that displacement in the load's sweep, even on refits.
      const frozen = fraction === 0 && cad.visuals.has(p.holder);
      const motion = { from: placed.pose, to: frozen ? placed.pose : commanded ?? composePose(grip.to, placed.offset) };
      if (!commanded && placed.knob && hand) {
        // The cook keeps the food level while the wrist rotates around the round knob.
        // Its measured centre must travel with the pads throughout the swept step.
        const held = transformPoint(hand.to, placed.knob.inHand);
        const nominal = transformPoint(motion.to, placed.knob.onTray);
        for (const axis of [0, 1, 2] as const) motion.to.p[axis] += held[axis] - nominal[axis];
      }
      placed.motion = motion;
      const carried = proposal.carried ??= {};
      const wrist = grip.rigidLink && proposal.links[grip.rigidLink];
      if (!commanded && grip.rigidLink && wrist) {
        const offset = composePose(invertPose(wrist.from), motion.from), end = composePose(wrist.to, offset);
        // Only use a fixed attachment if it also reproduces the actual target steel.
        // A supported pour or changing grip keeps its independently driven trajectory.
        if (Math.hypot(...end.p.map((x, i) => x - motion.to.p[i]!)) < 1e-8 && quatAngle(end.q, motion.to.q) < 1e-8) {
          this.world.attachVessel(p.id, p.holder, grip.rigidLink, offset);
          delete carried[p.id];
          continue;
        }
      }
      this.world.attachVessel(p.id, p.holder);
      carried[p.id] = motion;
    }
    this.grasp.update(intent, new Map(physical.map((p) => [p.id, p.holder])), cad);
  }
  /**
   * A robot in FrankenSim's world has already moved from the pose this scene last accepted to the one its body is in.
   * Each link's straight chord between the two bends the body by microns, and a shoulder resting on the waist then
   * refuses its own pelvis's sway. Refused, the accepted pose stays behind while the body goes on, and the next chord
   * is longer still. So sweep that move with the robot's own links exempt from each other, and its hands and load
   * against everyone and everything else. Where it is clear, the step (its own links included) starts from the body.
   * Where steel is in the way, the accepted pose stands.
   */
  private followBody(id: string, accepted: PosedBody, body: Pick<PosedBody, "root" | "links" | "grip">, proposals: AgentProposal[]) {
    const loads = [...this.placed].filter(([, p]) => p.holder === id);
    const grip = body.grip ?? accepted.grip;
    if (loads.some(([, p]) => p.driven || !p.offset) || loads.length && !grip) return;
    const moved = new Map(loads.map(([load, p]) => [load, composePose(grip!, p.offset!)]));
    const still = (m: LinkMotion): LinkMotion => ({from: m.from, to: m.from});
    const each = (motions: Record<string, LinkMotion> | undefined, f: (m: LinkMotion, name: string) => LinkMotion) =>
      Object.fromEntries(Object.entries(motions ?? {}).map(([name, m]) => [name, f(m, name)]));
    const own = proposals.find(p => p.id === id)!;
    const sweep = proposals.map((p): AgentProposal => p !== own
      ? {...p, root: still(p.root), links: each(p.links, still), carried: p.carried && each(p.carried, still)}
      : {id, root: {from: accepted.root, to: body.root},
        links: each(own.links, (m, link) => ({from: m.from, to: body.links[link] ?? m.from})),
        carried: own.carried && each(own.carried, (m, load) => ({from: m.from, to: moved.get(load)!}))});
    const undo = this.world.allowContact({agent: id}, {agent: id});
    let clear: boolean;
    try { clear = this.world.resolve(sweep).agents.get(id)!.fraction >= 1; }
    finally { undo(); }
    if (!clear) return;
    accepted.root = body.root;
    accepted.links = body.links;
    accepted.grip = grip;
    own.root = {from: body.root, to: own.root.to};
    own.links = each(own.links, (m, link) => ({from: body.links[link] ?? m.to, to: m.to}));
    for (const [load, pose] of moved) this.placed.get(load)!.pose = pose;
  }
  /**
   * Whether the body puts a solid of the robot deeper into `prop` than the accepted pose does, where its grasp
   * refuses one: a rigid finger shell in the steel, or a pad past its give.
   */
  private bodyIntrudes(id: string, prop: string, body: Pick<PosedBody, "root" | "links">,
    accepted: {root: RigidPose; links: Record<string, RigidPose>}, cad: KitchenCadFleet) {
    if (!this.world.hasAgent(prop)) return false;
    const before = this.grasp.refusedDepth(id, prop, cad);
    this.world.setAgentPose(id, body.root, body.links);
    try { return this.grasp.refusedDepth(id, prop, cad) < Math.min(0, before); }
    finally { this.world.setAgentPose(id, accepted.root, accepted.links); }
  }
  /**
   * Whether an unladen world robot's unclipped body step intrudes deeper into any dynamic peer
   * (another robot, cook, or carried vessel) than its accepted pose.
   */
  private bodyIntrudesPeer(
    id: string,
    body: Pick<PosedBody, "root" | "links">,
    accepted: {root: RigidPose; links: Record<string, RigidPose>},
    peers: readonly string[],
  ) {
    const nearby = peers.filter(peer => {
      if (peer === id) return false;
      const p = this.world.committedPose(peer)?.root.p;
      if (!p) return false;
      const dx = body.root.p[0] - p[0], dy = body.root.p[1] - p[1];
      return dx * dx + dy * dy < 6.25;
    });
    if (!nearby.length) return false;
    const minGap = (peer: string) => {
      let low = Infinity;
      for (const c of this.world.gapsBetween({agent: id}, {agent: peer}, 0)) {
        if (!c.compliant && c.gap_m < low) low = c.gap_m;
      }
      return low;
    };
    const before = nearby.map(minGap);
    this.world.setAgentPose(id, body.root, body.links);
    try {
      return nearby.some((peer, i) => minGap(peer) < Math.min(0, before[i]!));
    } finally {
      this.world.setAgentPose(id, accepted.root, accepted.links);
    }
  }
  /** Patrol and manual waypoints use the same posed links and moving fixture contacts as food service. */
  patrol(cad: KitchenCadFleet, from: FleetPacket, to: FleetPacket) {
    if (this.moving) to.moving_fixtures = [];
    return this.resolve(cad, from, to, [], p => cad.sync(p.robots, p.focal_robot, null, false),
      [], new Map(), to.sim_time_s - from.sim_time_s, []);
  }
  resolve(
    cad: KitchenCadFleet,
    from: FleetPacket,
    to: FleetPacket,
    staff: StaffMotionProposal[],
    /** Returns true when it leaves every matrix under `cad.group` up to date (the workcell's pose does). */
    pose: (p: FleetPacket, advance: boolean) => boolean | void,
    physical: PhysicalProp[],
    intent: Map<string, string>,
    dt: number,
    openDoors: string[],
    supportedMotion?: HeldMotion,
    refit?: {
      pose: (id: string, fraction: number) => StaffMotionProposal;
      physical: (people: readonly StaffMotionProposal[]) => PhysicalProp[];
      workArm?: (id: string) => boolean;
      withdrawing?: (id: string) => boolean;
      waitingForPeer?: (id: string) => string | undefined;
      priorWork?: ReadonlyMap<string, WorkGripSnapshot | undefined>;
    },
  ) {
    // A forced update of an unchanged tree recomputes the same bits. When the pose has already brought the whole
    // CAD group up to date, its links are read as they stand.
    const fromCurrent = pose(from, false) === true;
    const previous = this.robots(cad, from, intent, fromCurrent);
    // A held vessel and its carrier must start on the same clock. A world
    // step can translate and rotate the wrist *after* the scene clipped it.
    // Reuse the accepted link poses for every retry, so the fingers and the
    // steel cross that correction together and a rejected step moves neither.
    const measured = new Map<string, Pick<PosedBody, "root" | "links" | "grip">>();
    const dynamicPeers = [
      ...from.robots.map(r => r.id),
      ...staff.map(s => s.staff_id),
      ...[...this.placed.entries()].filter(([, p]) => p.holder !== null).map(([id]) => id),
    ];
    for (const robot of from.robots) {
      const body = previous.get(robot.id);
      if (!body || robot.joints.physics !== "frankensim-world") continue;
      // A moving control or lid has its own trajectory in the solver. Sweep
      // the reaching fingers from the same instant, including after release.
      const target = intent.get(robot.id);
      const reaching = !this.world.hasCarriedVessel(robot.id) &&
        !(target && cad.saveWorkGrip(robot.id)?.activeMask &&
          physical.some(p => p.id === target && (p.rinsePaddle || p.movableLid)));
      const accepted = this.world.committedPose(robot.id);
      if (!accepted) continue;
      // Closing on a placed prop, the scene stops a rigid finger at the steel while the body sways on.
      // Likewise, an unladen world robot that coasts toward a cook, peer robot or carried vessel—or an
      // empty hand backing off a blocked pickup without grasp intent—can land inside unswept unless we
      // hold its accepted pose until the body returns clear (without granting any grasp exemptions).
      if (reaching) {
        const withdrawing = Boolean(!target && refit?.withdrawing?.(robot.id));
        const targetIntrudes = Boolean(target && this.bodyIntrudes(robot.id, target, body, accepted, cad));
        const peerIntrudes = !withdrawing && !targetIntrudes && this.bodyIntrudesPeer(robot.id, body, accepted, dynamicPeers);
        if (!withdrawing && !targetIntrudes && !peerIntrudes) continue;
      }
      measured.set(robot.id, {root: body.root, links: body.links, grip: body.grip});
      if (body.grip && body.pinch) {
        // Start the grip at the same instant as its wrist. A clipped lift
        // can rebind an already held pan on the next tick. Binding the
        // accepted steel to the newer world wrist slips it out of the pads.
        const wrist = body.pinch.link, b = body.links[wrist], a = accepted.links[wrist];
        if (a && b) body.grip = composePose(composePose(a, invertPose(b)), body.grip);
      }
      body.root = accepted.root;
      body.links = accepted.links;
    }
    const beforeWork = refit?.priorWork ?? new Map(from.robots.map(r => [r.id, cad.saveWorkGrip(r.id)]));
    const toCurrent = pose(to, true) === true;
    const next = this.robots(cad, to, intent, toCurrent);
    this.nextGrips.clear();
    const proposeRobot = (id: string, b: PosedBody): AgentProposal => {
      const a = previous.get(id)!;
      const links: AgentProposal["links"] = {};
      for (const [link, end] of Object.entries(b.links)) {
        links[link] = { from: a.links[link] ?? end, to: end };
      }
      if (a.grip && b.grip) {
        const first = a.pinch, last = b.pinch;
        const rigid = first && last && first.link === last.link && first.angles.length === last.angles.length &&
          first.angles.every((angle, i) => Math.abs(angle - last.angles[i]!) < 1e-9);
        this.nextGrips.set(id, { from: a.grip, to: b.grip, rigidLink: rigid ? first.link : undefined });
      }
      return { id, root: { from: a.root, to: b.root }, links };
    };
    const robotIds = [...next.keys()].filter(id => previous.has(id));
    const proposals = robotIds.map(id => proposeRobot(id, next.get(id)!));
    for (const id of this.bodyIdentity.keys()) {
      if (!next.has(id)) {
        this.world.removeAgent(id);
        this.bodyIdentity.delete(id);
      }
    }
    for (const id of this.staffPresets.keys()) {
      if (!staff.some((p) => p.staff_id === id)) {
        this.world.removeAgent(id);
        this.staffPresets.delete(id);
      }
    }
    const proposePerson = (person: StaffMotionProposal) => {
      const preset = person.hands?.preset;
      if (!this.world.hasAgent(person.staff_id) || this.staffPresets.get(person.staff_id) !== preset) {
        const body = staffAgentDef(person.staff_id, person.volumes_from);
        if (person.hands) {
          const hands = handModel(person.hands.preset).bones;
          body.links = body.links.filter((link) => link.id !== "hand_R" && link.id !== "hand_L");
          for (const bone of hands) body.links.push({ id: bone.name, shapes: [{ kind: "hull", points: bone.vertices }] });
        }
        this.world.registerAgent(body);
        this.staffPresets.set(person.staff_id, preset);
      }
      const { staff_id, from, to, volumes_from, volumes_to } = person;
      const body = staffProposal({ staff_id, from, to, volumes_from, volumes_to });
      if (person.hands) for (const [name, pose] of Object.entries(person.hands.to)) {
        body.links[name] = { from: person.hands.from[name]!, to: pose };
      }
      const a = person.sockets_from.pinch_grip_R, b = person.sockets_to.pinch_grip_R;
      this.nextGrips.set(staff_id, {
        from: planarPose(a[0], a[1], from.yaw, a[2]),
        to: planarPose(b[0], b[1], to.yaw, b[2]),
      });
      return body;
    };
    const staffStart = proposals.length;
    for (const person of staff) {
      proposals.push(proposePerson(person));
    }
    this.props(physical, proposals, intent, cad, supportedMotion);
    const acceptFixtures = this.fixtures(to, dt, openDoors, proposals);
    this.last = this.world.resolve(proposals);
    if (refit || robotIds.length) {
      const scale = new Map<string, number>();
      const blockers = new Map<string, ContactPoint[]>();
      const people = [...staff];
      const actors = robotIds.concat(refit ? people.map(p => p.staff_id) : []);
      let fullWork: typeof beforeWork | undefined;
      const started = performance.now();
      const firstMs = this.last.stats.ms;
      for (let attempt = 0;; attempt++) {
        let swept = false;
        for (const [id, body] of measured) {
          const stopped = this.last.agents.get(id);
          if (!stopped || stopped.fraction >= 1 || !stopped.contacts.length ||
              stopped.contacts.some(c => c.a.agent !== id || c.b.agent !== id)) continue;
          measured.delete(id);
          this.followBody(id, previous.get(id)!, body, proposals);
          swept = true;
        }
        // Either way that sweep has left its own poses in the scene, and the step has yet to be taken from its start.
        if (swept) {
          this.props(refit ? refit.physical(people) : physical, proposals, intent, cad, supportedMotion, scale);
          const prior = this.last.stats;
          this.last = this.world.resolve(proposals);
          addStats(this.last.stats, prior);
        }
        const partial = actors.filter(id => {
          const actor = this.last!.agents.get(id);
          if (!actor || scale.get(id) === 0 || actor.fraction >= 1) return false;
          if (actor.fraction > 0) return true;
          // Keep the yielding chassis at its accepted motors and sweep its
          // colleague's step again against every link and any carried vessel.
          const robot = from.robots.find(r => r.id === id);
          const stopped = robot && robot.velocity.linear_mps.every(v => v === 0) && robot.velocity.angular_rps.every(v => v === 0);
          const peer = (robot?.payload || stopped) && refit?.waitingForPeer?.(id);
          return Boolean(peer && actor.contacts.some(c => c.a.agent === peer || c.b.agent === peer));
        });
        if (!partial.length) break;
        // Joint motion and staff IK follow curves through the world, while each CCD
        // trial interpolates rigid links. Rebuild the actual shortened endpoints and
        // sweep all of their carried solids against the original fixture/peer motions.
        // At the retry bound, hold the original stance and recheck the fleet.
        // A world robot holding while a colleague steps clear can still carry a braking
        // coast-over from its accepted pose. Freeze that holding robot at its accepted
        // pose first so its colleague's full separating step is checked cleanly against it.
        const holdAtAccepted = new Map<string, string>();
        for (const id of partial) {
          const actor = this.last!.agents.get(id)!;
          const robot = from.robots.find(r => r.id === id);
          const peer = robot && measured.has(id) ? refit?.waitingForPeer?.(id) : undefined;
          if (peer && actor.contacts.some(c => c.a.agent === peer || c.b.agent === peer)) {
            holdAtAccepted.set(id, peer);
          }
        }
        const freeze = attempt >= 3;
        for (const id of partial) {
          const clipped = this.last.agents.get(id)!;
          if (clipped.contacts.length) blockers.set(id, clipped.contacts);
          if (holdAtAccepted.has(id)) {
            scale.set(id, 0);
            continue;
          }
          // If this separating peer was only clipped by a holding world robot's coast-over,
          // re-sweep its full step against that robot held at its accepted pose.
          if (holdAtAccepted.size && clipped.contacts.length && clipped.contacts.every(c => {
            const other = c.a.agent === id ? c.b.agent : c.b.agent === id ? c.a.agent : undefined;
            if (!other) return false;
            for (const [holder, peer] of holdAtAccepted) {
              if (peer !== id) continue;
              const holderRes = this.last!.agents.get(holder);
              if (other === holder || (holderRes && Object.hasOwn(holderRes.carried, other))) return true;
            }
            return false;
          })) {
            continue;
          }
          // A wrist can hit at the very end of the shortened trial. Keep the first
          // correction close to the measured steel, then bisect if FK still touches.
          const priorScale = scale.get(id);
          const f = freeze ? 0 : priorScale === undefined ? clipped.fraction
            : priorScale * (previous.has(id) && attempt === 1
              ? 0.999 * clipped.fraction : Math.min(0.5, clipped.fraction));
          scale.set(id, f);
          const i = people.findIndex(p => p.staff_id === id);
          if (i >= 0 && refit) {
            people[i] = refit.pose(id, f);
            proposals[staffStart + i] = proposePerson(people[i]!);
          }
        }
        const refitRobots = partial.filter(id => previous.has(id));
        if (refitRobots.some(id => (scale.get(id) ?? 1) > 0)) {
          fullWork ??= new Map(to.robots.map(r => [r.id, cad.saveWorkGrip(r.id)]));
          const projected = projectFleetMotion(from, to, scale);
          for (const [i, robot] of projected.robots.entries()) {
            const f = scale.get(robot.id) ?? 1, start = beforeWork.get(robot.id), end = fullWork.get(robot.id);
            if (start && end) cad.restoreWorkGrip(robot.id, start, f, end);
            // The service takes the restored six-axis dog command even during a
            // loaded walk with idle IK. Patrol follows its unloaded phase instead.
            if (robot.archetype_id === "quad-arm" && refit?.workArm) {
              const before = from.robots.find(r => r.id === robot.id);
              if (before) projected.robots[i] = projectRobotMotion(before, to.robots[i]!, f,
                refit.workArm(robot.id) ? cad.readWorkArmCommand(robot.id) : null);
            }
          }
          // captureGait reapplies only the working hand. Its inactive counterpart and
          // every parked joint must use the same packet the browser will redraw.
          cad.sync(projected.robots, projected.focal_robot, null, false);
          refreshSyncedFleet(cad);
          const fitted = this.robots(cad, projected, intent, true);
          for (const [i, id] of robotIds.entries()) {
            proposals[i] = proposeRobot(id, scale.get(id) === 0 ? previous.get(id)! : fitted.get(id)!);
          }
        } else if (refitRobots.length) {
          for (const id of refitRobots) {
            const start = beforeWork.get(id);
            if (start) {
              const current = cad.saveWorkGrip(id);
              if (current && current.hand !== start.hand) {
                fullWork ??= new Map(to.robots.map(r => [r.id, cad.saveWorkGrip(r.id)]));
                cad.restoreWorkGrip(id, start, 0, fullWork.get(id));
              }
            }
            const i = robotIds.indexOf(id);
            if (i >= 0) proposals[i] = proposeRobot(id, previous.get(id)!);
          }
        }
        this.props(refit ? refit.physical(people) : physical, proposals, intent, cad, supportedMotion, scale);
        const prior = this.last.stats;
        this.last = this.world.resolve(proposals);
        addStats(this.last.stats, prior);
      }
      if (fullWork) {
        // Existing callers restore the work motors once from the original proposal.
        // Leave those original endpoints in CAD, never an already shortened trial.
        for (const [id, end] of fullWork) {
          const start = beforeWork.get(id);
          if (start && end) cad.restoreWorkGrip(id, start, 1, end);
        }
        cad.sync(to.robots, to.focal_robot, null, false);
      }
      if (scale.size) this.last.stats.ms = firstMs + performance.now() - started;
      for (const [id, f] of scale) {
        const accepted = this.last.agents.get(id)!;
        accepted.fraction *= f;
        // A short step can now be clear. Preserve the rejected sweep's actual
        // blocker for the traffic controller without reporting a resting touch.
        if (!accepted.contacts.length) for (const c of blockers.get(id) ?? []) {
          accepted.contacts.push(c);
          if (!this.last.contacts.includes(c)) this.last.contacts.push(c);
        }
      }
    }
    for (const p of physical) {
      if (p.rinsePaddle) p.rinsePaddle.accept(this.last.agents.get(p.id)!.fraction);
      if (!p.movableLid) continue;
      const result = this.last.agents.get(p.id)!;
      const placed = this.placed.get(p.id)!;
      placed.pose = result.root;
      const current = kitchenLocalPoseFromThreeMatrix(p.mesh.matrixWorld);
      if (current.p.some((v,i) => Math.abs(v-result.root.p[i]!)>1e-12) || quatAngle(current.q,result.root.q)>1e-7) {
        const { p:position, q } = result.root, parent = p.mesh.parent;
        p.mesh.position.set(position[0], position[2], -position[1]);
        p.mesh.quaternion.set(q[0], q[2], -q[1], q[3]);
        if (parent) {
          parent.worldToLocal(p.mesh.position);
          p.mesh.quaternion.premultiply(parent.getWorldQuaternion(new Quaternion()).invert());
        }
        p.mesh.updateWorldMatrix(false, true);
      }
      p.movableLid.accept(result.root);
    }
    this.grasp.observe();
    acceptFixtures();
    for (const a of this.last.agents.values()) {
      // A refit can retain the pair that stopped an earlier trial. Read its two solids
      // only after every actor's final sweep, while keeping the trial witness for the motor.
      this.world.measureCommittedSelfGaps(a.contacts);
      cad.observeWorkContacts(a.id, a.contacts, a.fraction);
      for (const [id, pose] of Object.entries(a.carried)) {
        const placed = this.placed.get(id);
        if (placed) {
          placed.pose = pose;
          // After truncation the wrist is reconstructed from its joint angles, while the
          // pan stops on its swept chord. Resume the rigid hotel carry at the accepted
          // hand-to-steel transform instead of pulling the handle toward the pickup fit.
          if (id === "pasta-pan" && cad.visuals.get(a.id)?.archetypeId === "optimus" &&
            a.fraction > 0 && a.fraction < 1) placed.offset = undefined;
        }
      }
    }
    for (const p of physical) p.fittedLid?.acceptFitted(p.mesh, this.placed.get(p.id)!.pose);
    return new Map([...this.last.agents].map(([id, accepted]) => [id, accepted.fraction]));
  }
}

/**
 * Preview a facing-held unladen cook step against the current stationary
 * `SpatialContactWorld` without mutating either the live crew or committed poses.
 * Returns true only when every swept tick through arrival is accepted at fraction 1.
 */
export function fittedStaffRetreatClear(
  world: SpatialContactWorld,
  crew: KitchenStaffCrew,
  staffId: string,
  goal: FloorPoint,
  facing: number,
  dt: number,
  toleranceM = 0.06,
  braceArm?: "L" | "R",
): boolean {
  const saved = world.committedPose(staffId);
  const probe = crew.cloneMember(staffId);
  if (!saved || !probe || !(dt > 0) || !Number.isFinite(dt) ||
      !Number.isFinite(facing) || !Number.isFinite(goal[0]) || !Number.isFinite(goal[1]) ||
      probe.frames()[0]?.carried || world.hasCarriedVessel(staffId)) return false;
  const dispatched = probe.dispatch({
    staff_id: staffId,
    seq: probe.dispatchSeq(staffId) + 1,
    goal: { x: goal[0], y: goal[1], yaw: facing },
    via: [],
    activity: "walk",
    walk_facing_rad: facing,
  });
  if (!dispatched) return false;
  const maxSteps = Math.max(1, Math.ceil(2.5 / dt));
  try {
    for (let i = 0; i < maxSteps; i++) {
      const proposed = probe.propose(dt)[0];
      if (!proposed) return false;
      const step = braceArm ? probe.steadyFreeArm(staffId, braceArm) : proposed;
      const proposal = staffProposal(step);
      if (step.hands) {
        for (const [name, pose] of Object.entries(step.hands.to)) {
          proposal.links[name] = { from: step.hands.from[name] ?? pose, to: pose };
        }
      }
      const res = world.resolve([proposal]);
      const r = res.agents.get(staffId);
      if (!r || r.fraction < 1) return false;
      probe.commitFraction(staffId, 1);
      const f = probe.frames()[0];
      if (!f) return false;
      if (Math.hypot(f.root.x - goal[0], f.root.y - goal[1]) <= toleranceM) return true;
    }
    return false;
  } finally {
    world.setAgentPose(staffId, saved.root, saved.links);
  }
}
