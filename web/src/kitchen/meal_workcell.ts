import { Box3, Object3D, Quaternion, Vector3 } from "three";
import {
  HEAVY_DUAL_HAND_THRESHOLD_KG,
  KitchenStaffCrew,
  parseStaffManifest,
  STAFF_FACING_WALK_MAX_M,
  type StaffFrame,
  type StaffGesture,
  type StaffMotionProposal,
  type StaffRigManifest,
} from "./kitchen_staff";
import type { KitchenStaffView } from "./staff_rig";
import { KitchenCadFleet } from "./body_mesh";
import { CommissaryFleetController, type FleetPacket, type KitchenAabb, type Vec3 } from "./lie_fleet";
import { ARCHETYPE_CATALOG } from "./frankensim_physics";
import {
  type FixtureRow,
  type FloorPoint,
  KitchenMealService,
  type MealAssignment,
  type MealMenu,
  type MealStations,
  mealStations,
  type MealWorker,
} from "./meal_service";
import { type KitchenMeasurements, loadKitchenMeasurements } from "./meal_thermal";
import { KitchenWalkMap } from "./meal_navigation";
import {
  convexHull,
  MealTraffic,
  staffTrafficAgent,
  type TrafficActivity,
  type TrafficAgent,
  trafficBlockers,
  trafficDispatch,
} from "./meal_traffic";
import { ServiceContacts } from "./meal_contacts";
import { MealProps } from "./meal_props";
import { ServicePanel } from "./meal_panel";
import { type WorkGripSnapshot, workToolForArchetype } from "./work_grip";

interface WorkcellOptions {
  scene: Object3D;
  contacts: ServiceContacts;
  manifest: { fixtures: FixtureRow[] };
  controller: CommissaryFleetController;
  cadFleet: KitchenCadFleet;
  onRosterChange?: () => void;
  clockHeld?: () => boolean;
  onShowPass?: (dock: MealStations["pass"]) => void;
  onShowStation?: (dock: MealStations["pass"]) => void;
}
type Mode = "hybrid" | "human";
interface Withdrawal {
  job: string;
  source: keyof MealStations;
  stance: FloorPoint;
  yaw: number;
  steps: Vector3[];
  index: number;
  exit?: FloorPoint;
  cleared: boolean;
}
const gestures: Record<string, StaffGesture> = {
  knife: "chop",
  wash: "touch",
  "pasta-in": "stir",
  broth: "stir",
  "beans-in": "stir",
  "broccoli-finish": "stir",
  serve: "ladle",
  "broccoli-serve": "ladle",
  "lemon-wash": "wash",
};
const chefs = [
  { id: "chef-prep", preset: "p50", x: 3.88, y: 13.05, yaw: 0 },
  { id: "chef-line", preset: "p95", x: 13.82, y: 9.78, yaw: 0 },
] as const;

export async function createMealWorkcell(options: WorkcellOptions) {
  const stations = mealStations(options.manifest.fixtures);
  const [rigs, measurements, props, { KitchenStaffView }] = await Promise.all([
    fetch("/kitchen/staff/staff_rig_manifest.json").then(async (r) => {
      if (!r.ok) throw new Error("Kitchen staff rig manifest unavailable");
      return parseStaffManifest(await r.json());
    }),
    loadKitchenMeasurements(),
    MealProps.load(stations),
    import("./staff_rig"),
  ]);
  const view = await KitchenStaffView.load(rigs, chefs.map((c) => c.preset));
  return new MealWorkcell(options, stations, rigs, measurements, props, view);
}

export class MealWorkcell {
  private batch: KitchenMealService | null = null;
  private crew: KitchenStaffCrew;
  private people: StaffFrame[] = [];
  private pending: StaffMotionProposal[] = [];
  private routes = new Map<string, string>();
  private docks = new Map<string, FloorPoint>();
  private waiting = new Map<string, FloorPoint>();
  private ready = new Map<string, boolean>();
  private claimedTarget = new Map<string, Vector3>();
  private handStages = new Map<string, { key: string; step: number; closing?: boolean }>();
  private staffAprons = new Map<string, { task: string; at: FloorPoint; facing: number; aligned: boolean }>();
  private intermediate = new Map<string, Vector3>();
  private commandSeq = 0;
  private heatOnlyS = 0;
  private contactTicks = 0;
  private lastPanel: MealWorker[] = [];
  private walkMap: KitchenWalkMap;
  private transitMaps = new Map<MealWorker["role"], KitchenWalkMap>();
  private tallCookAisles?: KitchenWalkMap;
  private traffic?: MealTraffic;
  private trafficSeconds = 0;
  private givingWay = new Set<string>();
  private contacts: ServiceContacts;
  private panel?: ServicePanel;
  private at = new Vector3();
  private blade = { belly: new Vector3(), heel: new Vector3(), tip: new Vector3() };
  private cuttingWorker?: string;
  private carryLocal = new Map<string, Vector3>();
  private loadedAisles = new Map<string, { radius: number; walk: KitchenWalkMap }>();
  private withdrawals = new Map<string, Withdrawal>();
  private releasing = new Map<
    string,
    {
      job: MealAssignment["id"];
      object: string;
      stance: FloorPoint;
      yaw: number;
      target?: Vector3;
      exit?: FloorPoint;
      retreatLocal?: Vector3;
      waistPitch?: number;
    }
  >();
  private stepSeconds = 1 / 30;
  constructor(
    private options: WorkcellOptions,
    private stations: MealStations,
    private rigs: StaffRigManifest,
    private lab: KitchenMeasurements,
    private props: MealProps,
    private staff?: KitchenStaffView,
  ) {
    this.crew = new KitchenStaffCrew(rigs);
    this.contacts = options.contacts;
    const m = options.controller.map;
    this.walkMap = new KitchenWalkMap(m.room_width_m, m.room_depth_m, m.static_aabbs, 0.30, 1.85);
    if (typeof document !== "undefined") {
      this.panel = new ServicePanel(
        (mode, menu, startAt) =>
          this.start(mode, menu, new KitchenMealService(this.stations, this.lab, mode, menu, startAt)),
        () => this.advanceCooking(),
        () => this.options.onShowPass?.(this.stations.pass),
        (id) => this.options.onShowStation?.(this.stations[id]),
      );
    }
    options.scene.add(props.root);
    if (staff) options.scene.add(staff.group);
    props.root.visible = false;
    if (staff) staff.group.visible = false;
    this.panel?.update(null, [], false, 0, true);
  }
  start(mode: Mode, menu: MealMenu = "soup-and-broccoli", initialBatch?: KitchenMealService) {
    if (initialBatch && (initialBatch.mode !== mode || initialBatch.menu !== menu)) {
      throw new Error("Prepared inventory must match the selected crew and menu");
    }
    this.options.controller.setMotionAcceptance(null);
    this.options.controller.startServiceShift(mode);
    if (this.batch !== initialBatch) this.batch?.cutting.dispose();
    this.cuttingWorker = undefined;
    this.options.onRosterChange?.();
    this.contacts.reset();
    this.props.reset();
    this.carryLocal.clear();
    this.loadedAisles.clear();
    this.givingWay.clear();
    this.withdrawals.clear();
    this.releasing.clear();
    this.crew = new KitchenStaffCrew(this.rigs);
    this.batch = initialBatch ?? new KitchenMealService(this.stations, this.lab, mode, menu);
    this.pending = [];
    this.routes.clear();
    this.docks.clear();
    this.ready.clear();
    this.claimedTarget.clear();
    this.handStages.clear();
    this.staffAprons.clear();
    this.intermediate.clear();
    this.heatOnlyS = 0;
    this.contactTicks = 0;
    this.waiting.clear();
    for (const r of this.options.controller.robots) {
      // The fixed-hand G1 waits beside packout while the handlers use the range doors.
      const bay: FloorPoint = [11.90, 7.56];
      this.waiting.set(
        r.id,
        r.archetype_id === "g1" && this.walkMap.clear(bay, bay) ? bay : [r.pose.t[0], r.pose.t[1]],
      );
    }
    for (const c of chefs) {
      this.waiting.set(c.id, [c.x, c.y]);
      this.crew.dispatch({
        staff_id: c.id,
        preset: c.preset,
        seq: ++this.commandSeq,
        at: c,
        goal: c,
        activity: "walk",
      });
    }
    this.people = this.crew.frames();
    this.props.root.visible = true;
    if (this.staff) this.staff.group.visible = true;
    this.options.controller.setMotionAcceptance((a, b) => this.accept(a, b), { coldRoomDoors: true });
    const map = this.options.controller.map;
    this.walkMap = new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, 0.30, 1.85);
    this.traffic = new MealTraffic(this.walkMap, map.room_width_m, map.room_depth_m);
    this.trafficSeconds = 0.16;
    this.transitMaps.clear();
    this.tallCookAisles = new KitchenWalkMap(
      map.room_width_m,
      map.room_depth_m,
      map.static_aabbs,
      0.66,
      1.85,
    );
    for (const [role, radius] of [["cook", 0.43], ["humanoid", 0.55], ["arm-dog", 0.62]] as const) {
      this.transitMaps.set(
        role,
        new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, radius, 1.85),
      );
    }
    this.syncVisuals();
    if (this.batch.startAt === "pass") this.options.onShowPass?.(this.stations.pass);
  }
  stop() {
    this.options.controller.setMotionAcceptance(null);
    this.batch?.cutting.dispose();
    this.cuttingWorker = undefined;
    for (const r of this.options.controller.robots) {
      this.options.controller.setPayload(r.id, 0);
      if (r.archetype_id === "quad-arm") this.options.controller.setWorkArmCommand(r.id, undefined);
      this.options.cadFleet.setWorkTarget(r.id, null);
    }
    this.batch = null;
    this.pending = [];
    this.ready.clear();
    this.claimedTarget.clear();
    this.props.root.visible = false;
    if (this.staff) this.staff.group.visible = false;
    this.panel?.update(null, [], false, 0, true);
  }
  private workers(packet: FleetPacket): MealWorker[] {
    const reached = (id: string, p: FloorPoint) => {
      const dock = this.docks.get(id);
      if (!dock || this.givingWay.has(id)) return false;
      const separation = Math.hypot(p[0] - dock[0], p[1] - dock[1]);
      return separation < 0.11 || (separation < 0.26 && this.ready.get(id) === true);
    };
    const canAct = (id: string, a: MealAssignment) => {
      if (!this.ready.get(id)) return false;
      const cargo = this.batch?.cargo(a.id);
      return a.phase !== "collect" || !cargo ||
        this.contacts.canCollect(a.station, this.props.cargo.get(cargo));
    };
    const workers: MealWorker[] = this.people.map((f) => ({
      id: f.staff_id,
      role: "cook",
      position: [f.root.x, f.root.y],
      atDock: () => reached(f.staff_id, [f.root.x, f.root.y]),
      handReady: (a) => canAct(f.staff_id, a),
    }));
    for (const robot of packet.robots) {
      const role = robot.archetype_id === "quad-arm"
        ? "arm-dog"
        : ["optimus", "g1", "humanoid"].includes(robot.archetype_id)
        ? "humanoid"
        : null;
      if (role) {
        workers.push({
          id: robot.id,
          role,
          tool: workToolForArchetype(robot.archetype_id),
          position: [robot.pose_blender_m.x, robot.pose_blender_m.y],
          atDock: () => reached(robot.id, [robot.pose_blender_m.x, robot.pose_blender_m.y]),
          handReady: (a) => canAct(robot.id, a),
        });
      }
    }
    return workers;
  }
  private target(a: MealAssignment) {
    const cook = this.people.some((f) => f.staff_id === a.worker);
    return this.props.targetFor(this.batch!, a, new Vector3(), cook ? "cook" : undefined);
  }
  private observeTraffic(dt: number, packet: FleetPacket) {
    const b = this.batch!;
    this.trafficSeconds += dt;
    if (!this.traffic || this.trafficSeconds < 0.16) return;
    const activity = (id: string, point: FloorPoint): TrafficActivity => {
      const withdrawal = this.withdrawals.get(id);
      if (this.releasing.get(id)?.target || withdrawal && !withdrawal.cleared) return "withdrawing";
      if (!b.assignments.has(id)) return "idle";
      const dock = this.docks.get(id);
      return dock && Math.hypot(point[0] - dock[0], point[1] - dock[1]) < 0.11 ? "working" : "crossing";
    };
    const addWork = (agent: TrafficAgent) => {
      const aim = this.claimedTarget.get(agent.id);
      if (aim && (agent.activity === "working" || agent.activity === "withdrawing")) {
        agent.reach = [[aim.x, -aim.z]];
      }
      const assignment = b.assignments.get(agent.id), item = assignment && b.cargo(assignment.id);
      if (!item || b.lots[item].holder !== agent.id) return agent;
      agent.carrying_kg = b.lots[item].kg + 0.25;
      const mesh = this.props.cargo.get(item);
      if (mesh) {
        const rect = new Box3().setFromObject(mesh);
        agent.footprint = convexHull([
          ...agent.footprint,
          ...[rect.min.x, rect.max.x].flatMap((x) =>
            [rect.min.z, rect.max.z].map((z) => [x, -z] as FloorPoint)
          ),
        ]);
      }
      return agent;
    };
    const agents: TrafficAgent[] = this.people.map((person) =>
      addWork(staffTrafficAgent(person, activity(person.staff_id, [person.root.x, person.root.y])))
    );
    for (const robot of packet.robots) {
      const spec = ARCHETYPE_CATALOG[robot.archetype_id];
      if (!spec) continue;
      const { x, y, yaw } = robot.pose_blender_m, cs = Math.cos(yaw), sn = Math.sin(yaw);
      const footprint: FloorPoint[] = [];
      for (const f of [-spec.hull_half_len_m, spec.hull_half_len_m]) {
        for (const l of [-spec.hull_half_wid_m, spec.hull_half_wid_m]) {
          footprint.push([x + f * cs - l * sn, y + f * sn + l * cs]);
        }
      }
      if (this.palm(robot.id, this.at)) footprint.push([this.at.x, -this.at.z]);
      agents.push(
        addWork({
          id: robot.id,
          kind: "robot",
          position: [x, y],
          yaw,
          footprint: convexHull(footprint),
          activity: activity(robot.id, [x, y]),
        }),
      );
    }
    this.traffic.observe(this.trafficSeconds, agents, trafficBlockers(this.contacts.last));
    this.trafficSeconds = 0;
  }
  private sinkPickup(a: MealAssignment | undefined) {
    return a?.station === "sink" && a.phase === "collect" && Boolean(this.batch?.cargo(a.id));
  }
  private coldPickup(a: MealAssignment | undefined) {
    return a?.phase === "collect" && (a.station === "cooler" || a.station === "freezer");
  }
  private path(from: FloorPoint, to: FloorPoint, worker: MealWorker) {
    const tall = this.people.some((p) => p.staff_id === worker.id && p.preset === "p95");
    const loaded = this.loadedAisles.get(worker.id);
    const wide = loaded?.walk ?? (tall ? this.tallCookAisles : this.transitMaps.get(worker.role));
    return this.aislePath(from, to, this.walkMap, wide, tall || Boolean(loaded));
  }
  private aislePath(
    from: FloorPoint,
    to: FloorPoint,
    narrow: KitchenWalkMap,
    wide?: KitchenWalkMap,
    tightGoal = false,
  ) {
    if (Math.hypot(from[0] - to[0], from[1] - to[1]) < 0.90 && narrow.clear(from, to)) return [to];
    if (!wide) return narrow.route(from, to);
    const route = wide.route(from, to);
    if (route.length) return route;
    // A handover stance can be closer to its own fixture than the safe transit width.
    // Connect that short apron segment to the first open aisle before rounding any corners.
    const apron = (p: FloorPoint): FloorPoint[] => {
      if (wide.clear(p, p)) return [p];
      const open: FloorPoint[] = [];
      for (const d of [0.30, 0.50, 0.75, 1.0]) {
        for (let i = 0; i < 12; i++) {
          const angle = i * Math.PI / 6,
            q: FloorPoint = [p[0] + d * Math.cos(angle), p[1] + d * Math.sin(angle)];
          if (wide.clear(q, q) && narrow.clear(p, q)) open.push(q);
        }
        if (open.length) break;
      }
      return open;
    };
    if (tightGoal || wide.clear(to, to)) {
      const departures = apron(from), arrivals = apron(to);
      for (const first of departures) {
        for (const last of arrivals) {
          const path = wide.route(first, last);
          if (path.length) return [...(first === from ? [] : [first]), ...path, ...(last === to ? [] : [to])];
        }
      }
    }
    return narrow.route(from, to);
  }
  private palm(id: string, out: Vector3) {
    const staff = this.people.find((person) => person.staff_id === id);
    if (staff) {
      const [x, y, z] = staff.sockets.pinch_grip_R;
      out.set(x, z, -y);
      return true;
    }
    return this.options.cadFleet.readToolFrame(id, out, new Quaternion());
  }
  /** Dispatch knows the shared crew poses and parking spaces. Leave other bodies room to finish their steps. */
  private routeAroundCrew(worker: MealWorker, route: FloorPoint[]) {
    const blocks: KitchenAabb[] = [];
    const add = (id: string, x: number, y: number, dx: number, dy: number) => {
      if (id !== worker.id) blocks.push({ id, min_m: [x - dx, y - dy, 0], max_m: [x + dx, y + dy, 2] });
    };
    for (const actor of this.options.controller.robots) {
      const spec = ARCHETYPE_CATALOG[actor.archetype_id];
      if (!spec || actor.id === worker.id) continue;
      const c = Math.abs(Math.cos(actor.yaw_rad)), s = Math.abs(Math.sin(actor.yaw_rad));
      const length = spec.hull_half_len_m + 0.12, width = spec.hull_half_wid_m + 0.10;
      add(actor.id, actor.pose.t[0], actor.pose.t[1], length * c + width * s, length * s + width * c);
      const park = this.waiting.get(actor.id);
      if (park && !this.batch?.assignments.has(actor.id)) add(actor.id, park[0], park[1], length, width);
    }
    for (const cook of this.people) {
      if (cook.staff_id === worker.id) continue;
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (const v of cook.volumes) {
        for (const p of [v.p0, v.p1]) {
          x0 = Math.min(x0, p[0] - v.radius_m);
          x1 = Math.max(x1, p[0] + v.radius_m);
          y0 = Math.min(y0, p[1] - v.radius_m);
          y1 = Math.max(y1, p[1] + v.radius_m);
        }
      }
      add(cook.staff_id, (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2 + 0.1, (y1 - y0) / 2 + 0.1);
    }
    if (!blocks.length || !route.length) return route;
    // The narrow fixture apron still uses the measured contact shapes. Reserve extra swing
    // space around peers so a boot or trailing shank clears before the bases pass.
    const margin = worker.role === "arm-dog" ? 0.50 : 0.34;
    for (const b of blocks) {
      for (const i of [0, 1] as const) {
        b.min_m[i] -= margin;
        b.max_m[i] += margin;
      }
    }
    const { room_width_m: width, room_depth_m: depth, static_aabbs } = this.options.controller.map;
    const peers = new KitchenWalkMap(width, depth, blocks, 0.30, 1.85);
    let start = worker.position;
    if (
      route.every((next) => {
        const clear = peers.clear(start, next);
        start = next;
        return clear;
      })
    ) return route;
    const obstacles = [...static_aabbs, ...blocks];
    const aisles = new KitchenWalkMap(width, depth, obstacles, 0.30, 1.85);
    const stride = worker.role === "arm-dog"
      ? 0.62
      : worker.role === "humanoid"
      ? 0.55
      : this.people.find((p) => p.staff_id === worker.id)?.preset === "p95"
      ? 0.66
      : 0.50;
    const wide = new KitchenWalkMap(
      width,
      depth,
      obstacles,
      Math.max(stride, this.loadedAisles.get(worker.id)?.radius ?? 0),
      1.85,
    );
    start = worker.position;
    const result: FloorPoint[] = [];
    // A waypoint from the static map may lie inside a colleague's new footprint.
    // Route past that waypoint to the next free one instead of steering right back into it.
    const stops = route.filter((next, i) => i === route.length - 1 || peers.clear(next, next));
    for (const next of stops) {
      if (wide.clear(start, next)) result.push(next);
      else {
        const detour = this.aislePath(start, next, aisles, wide, true);
        if (!detour.length) return route;
        result.push(...detour);
      }
      start = next;
    }
    return result;
  }
  private withdrawing(worker: MealWorker, assignment?: MealAssignment) {
    const cargo = assignment && this.batch!.cargo(assignment.id), lot = cargo && this.batch!.lots[cargo];
    const id = worker.id;
    if (!assignment || assignment.phase !== "deliver" || !lot || lot.holder !== id) {
      this.withdrawals.delete(id);
      this.carryLocal.delete(id);
      this.loadedAisles.delete(id);
      return false;
    }
    let motion = this.withdrawals.get(id);
    if (!motion || motion.job !== assignment.id) {
      if (lot.at === "in-pot" || lot.at === "served" || !this.palm(id, this.at)) return true;
      const yaw = this.stations[lot.at].yaw;
      const lift = this.at.clone();
      lift.y += 0.072;
      if (worker.role === "cook" && lot.at === "pantry") {
        // The wrist is level with the shelf lip. Bring the pan forward while lifting
        // so the heel of the hand stays on the aisle side of the steel.
        lift.addScaledVector(new Vector3(-Math.cos(yaw), 0, Math.sin(yaw)), 0.075);
      }
      // The pan must clear the sprayer before the cook draws it sideways into a carrying grip.
      const reach = worker.role === "arm-dog" || (worker.role === "cook" && lot.at === "sink")
        ? 0.34
        : worker.role === "cook"
        ? 0.16
        : 0.20;
      const clear = lift.clone().addScaledVector(new Vector3(-Math.cos(yaw), 0, Math.sin(yaw)), reach);
      const carry = clear.clone();
      carry.y += worker.role === "arm-dog" ? 0.17 : 0.065;
      motion = {
        job: assignment.id,
        source: lot.at,
        stance: [...worker.position],
        yaw,
        steps: [lift, clear, carry],
        index: 0,
        cleared: false,
      };
      this.withdrawals.set(id, motion);
    }
    const goal = motion.steps[motion.index];
    if (goal && this.palm(id, this.at) && this.at.distanceTo(goal) < 0.025) {
      motion.index++;
      if (motion.index === motion.steps.length) {
        const vis = this.options.cadFleet.visuals.get(id);
        if (vis) this.carryLocal.set(id, vis.container.worldToLocal(this.at.clone()));
        // A pan projects beyond the quadruped's nose and sweeps a wider arc as it turns.
        const load = worker.role === "arm-dog" && cargo ? this.props.cargo.get(cargo) : undefined;
        if (load) {
          const b = new Box3().setFromObject(load);
          const [x, y] = worker.position;
          const radius = 0.05 + Math.hypot(
            Math.max(Math.abs(b.min.x - x), Math.abs(b.max.x - x)),
            Math.max(Math.abs(-b.min.z - y), Math.abs(-b.max.z - y)),
          );
          const map = this.options.controller.map;
          this.loadedAisles.set(id, {
            radius,
            walk: new KitchenWalkMap(
              map.room_width_m,
              map.room_depth_m,
              map.static_aabbs,
              radius,
              1.85,
            ),
          });
        }
      }
    }
    if (motion.index === motion.steps.length) {
      if (motion.cleared) return false;
      if (!motion.exit) {
        for (const distance of [0.56, 0.46, 0.36, 0.25]) {
          const exit: FloorPoint = [
            motion.stance[0] - distance * Math.cos(motion.yaw),
            motion.stance[1] - distance * Math.sin(motion.yaw),
          ];
          if (this.walkMap.clear(motion.stance, exit)) {
            motion.exit = exit;
            break;
          }
        }
        if (!motion.exit) return true;
        const [x, y] = motion.exit;
        this.docks.set(id, motion.exit);
        this.claimedTarget.delete(id);
        this.ready.delete(id);
        if (worker.role === "cook") {
          const keepPinch = motion.source === "sink" && lot.kg + 0.28 < HEAVY_DUAL_HAND_THRESHOLD_KG;
          this.crew.dispatch({
            staff_id: id,
            seq: ++this.commandSeq,
            goal: { x, y, yaw: motion.yaw },
            walk_facing_rad: motion.yaw,
            activity: "carry",
            carry_hand: keepPinch ? "right" : "both",
            keep_grip: keepPinch,
            load: { id: cargo!, mass_kg: lot.kg + 0.28, size_m: [0.30, 0.22, 0.10] },
          });
        } else {this.options.controller.setTaskPath(id, [[x, y, 0]], "Clear the shelf", {
            yaw: motion.yaw,
            toleranceM: 0.035,
          });}
      }
      if (Math.hypot(worker.position[0] - motion.exit[0], worker.position[1] - motion.exit[1]) > 0.055) {
        return true;
      }
      motion.cleared = true;
      this.routes.delete(id);
      return false;
    }
    const aim = motion.steps[motion.index]!, key = [assignment.id, "withdraw", motion.index].join("/");
    if (this.routes.get(id) === key) return true;
    this.routes.set(id, key);
    this.ready.delete(id);
    this.intermediate.delete(id);
    this.docks.set(id, motion.stance);
    this.claimedTarget.set(id, aim);
    const [x, y] = motion.stance;
    if (worker.role === "cook") {
      this.crew.dispatch({
        staff_id: id,
        seq: ++this.commandSeq,
        goal: { x, y, yaw: motion.yaw },
        activity: "prep",
        gesture: "touch",
        work_point: { x: aim.x, y: -aim.z, z: aim.y },
      });
    } else {this.options.controller.setTaskPath(
        id,
        [[x, y, 0]],
        "Withdraw " + this.batch!.label(assignment.id),
        { yaw: motion.yaw, toleranceM: 0.035 },
      );}
    return true;
  }
  private releasingHandle(worker: MealWorker, assignment?: MealAssignment) {
    const release = this.releasing.get(worker.id);
    if (!release || release.job === assignment?.id) return false;
    if (release.exit) {
      if (Math.hypot(worker.position[0] - release.exit[0], worker.position[1] - release.exit[1]) > 0.065) {
        return true;
      }
      this.releasing.delete(worker.id);
      this.routes.delete(worker.id);
      return false;
    }
    if (!this.palm(worker.id, this.at)) return true;
    if (!release.target) {
      // Clear the handling bar along its approach before raising the unloaded wrist.
      // The quadruped's roll housing passes just below the tray's horizontal rim.
      const retreat = worker.role === "cook" ? 0.34 : 0.19;
      const lift = worker.role === "cook" ? 0.125 : worker.role === "arm-dog" ? -0.008 : 0.018;
      const out = new Vector3(-Math.cos(release.yaw), 0, Math.sin(release.yaw));
      const cargo = this.batch!.cargo(release.job);
      const load = cargo && this.props.cargo.get(cargo);
      if (load && worker.role === "humanoid") {
        // The payload may have settled at an angle to the counter. Clear the actual
        // handling bar along the outward radius of the accepted vessel pose.
        const fromLoad = this.at.clone().sub(load.getWorldPosition(new Vector3()));
        fromLoad.y = 0;
        if (fromLoad.lengthSq() > 0.0004) out.copy(fromLoad).normalize();
      }
      release.target = this.at.clone().addScaledVector(out, retreat);
      release.target.y += lift;
      const aim = release.target, [x, y] = release.stance;
      this.claimedTarget.set(worker.id, aim);
      this.intermediate.delete(worker.id);
      this.ready.delete(worker.id);
      if (worker.role === "cook") {
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x, y, yaw: release.yaw },
          activity: "prep",
          gesture: "touch",
          work_point: { x: aim.x, y: -aim.z, z: aim.y },
        });
      } else {this.options.controller.setTaskPath(worker.id, [[x, y, 0]], "Release and retract", {
          yaw: release.yaw,
          toleranceM: 0.035,
        });}
    }
    const opened = worker.role !== "cook" &&
      this.options.cadFleet.workContactReached(worker.id, this.at, 0.055);
    if (!opened && this.at.distanceTo(release.target) > 0.03) return true;
    for (const length of [0.46, 0.38, 0.29]) {
      const exit: FloorPoint = [
        release.stance[0] - length * Math.cos(release.yaw),
        release.stance[1] - length * Math.sin(release.yaw),
      ];
      if (!this.walkMap.clear(worker.position, exit)) continue;
      release.exit = exit;
      if (worker.role === "cook") {
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x: exit[0], y: exit[1], yaw: release.yaw },
          walk_facing_rad: release.yaw,
          activity: "walk",
        });
      } else {
        const vis = this.options.cadFleet.visuals.get(worker.id);
        if (vis) release.retreatLocal = vis.container.worldToLocal(this.at.clone());
        this.options.controller.setTaskPath(worker.id, [[exit[0], exit[1], 0]], "Clear the work surface", {
          yaw: release.yaw,
          toleranceM: 0.035,
        });
      }
      return true;
    }
    this.releasing.delete(worker.id);
    this.routes.delete(worker.id);
    return false;
  }
  private direct(worker: MealWorker, assignment: MealAssignment | undefined) {
    const b = this.batch!, ctrl = this.options.controller;
    if (this.releasingHandle(worker, assignment)) return;
    if (this.withdrawing(worker, assignment)) return;
    const priorDock = this.docks.get(worker.id);
    const near = assignment && priorDock &&
      Math.hypot(worker.position[0] - priorDock[0], worker.position[1] - priorDock[1]) < 0.10;
    const tool = assignment && this.props.tools.plan(b, assignment);
    const cook = worker.role === "cook" ? this.people.find((p) => p.staff_id === worker.id) : undefined;
    const apron = this.staffAprons.get(worker.id);
    const approachKey = assignment && assignment.id + "/" + assignment.station;
    const atApron = cook && apron && !apron.aligned && apron.task === approachKey &&
      Math.hypot(cook.root.x - apron.at[0], cook.root.y - apron.at[1]) < 0.055 &&
      Math.cos(cook.root.yaw - apron.facing) > Math.cos(0.045);
    if (atApron) {
      apron.aligned = true;
      this.routes.delete(worker.id);
    }
    const placing = cook && near && (!apron || apron.aligned && !atApron) &&
      (assignment?.phase === "deliver" || tool?.held) &&
      (cook.phase === "holding" || cook.phase === "working") &&
      Math.abs(
          Math.atan2(
            Math.sin(cook.root.yaw - this.stations[assignment.station].yaw),
            Math.cos(cook.root.yaw - this.stations[assignment.station].yaw),
          ),
        ) < 0.05;
    const taskKey = assignment
      ? [assignment.id, assignment.phase, assignment.station, tool?.key ?? ""].join("/")
      : "idle";
    let stage = this.handStages.get(worker.id);
    if (!stage || stage.key !== taskKey) {
      const sameOperation = stage?.key.split("/")[0] === assignment?.id;
      stage = { key: taskKey, step: tool && sameOperation ? 2 : 0 };
      this.handStages.set(worker.id, stage);
    }
    const routeKey = [taskKey, placing ? "place" : "route", stage.step].join("/");
    const key = routeKey + "/" + (this.traffic?.revision(worker.id) ?? 0);
    if (this.routes.get(worker.id) === key) return;
    let point: FloorPoint = this.waiting.get(worker.id) ?? worker.position,
      yaw: number | undefined,
      target: Vector3 | undefined;
    if (assignment) {
      const dock = this.stations[assignment.station];
      point = dock.approach;
      yaw = dock.yaw;
      target = this.target(assignment);
      const n: FloorPoint = [Math.cos(yaw), Math.sin(yaw)], seat = tool?.stancePoint ?? target;
      // Choose a real reach point along the front of this fixture, with clearance on both sides.
      // The support height and arm configuration determine how far back a worker can stand.
      const cold = assignment.station === "cooler" || assignment.station === "freezer";
      const hotLine = assignment.station === "soup" || assignment.station === "pasta";
      const rinse = assignment.id === "wash" && worker.role === "humanoid",
        retrieve = worker.role === "humanoid" && this.sinkPickup(assignment);
      const delivery = worker.role === "humanoid" && assignment.phase === "deliver";
      const hand = delivery ? this.options.cadFleet.saveWorkGrip(worker.id)?.hand : undefined;
      const shoulder = rinse
        ? 0.20
        : retrieve
        ? 0.14
        : delivery
        ? (hand === 1 ? 0.14 : -0.14)
        : worker.role === "cook" && assignment.phase === "deliver"
        ? -0.16
        : 0;
      const distance = rinse
        ? 0.587
        : delivery && assignment.station === "board"
        ? 0.665
        : retrieve || delivery
        ? 0.50
        : worker.role === "arm-dog"
        ? (hotLine && assignment.phase === "deliver" ? 0.84 : hotLine ? 0.65 : 0.81)
        : worker.role === "cook"
        ? (cold || assignment.station === "pantry" ||
            (assignment.phase === "deliver" && assignment.station === "sink")
          ? 0.50
          : 0.36)
        : cold
        ? 0.52
        : 0.39;
      for (let reach = distance; reach < 1.05; reach += 0.025) {
        const candidate: FloorPoint = [
          seat.x - reach * n[0] + shoulder * n[1],
          -seat.z - reach * n[1] - shoulder * n[0],
        ];
        if (this.walkMap.clear(candidate, candidate)) {
          point = candidate;
          break;
        }
      }
      if (tool && near && priorDock && Math.hypot(priorDock[0] - point[0], priorDock[1] - point[1]) < 0.04) {
        point = priorDock;
      }
    }
    let approachFacing: number | undefined;
    if (
      cook && assignment && yaw !== undefined && (
        (assignment.station === "pantry" && assignment.phase === "collect") ||
        (assignment.phase === "deliver" &&
          (assignment.station === "soup" || assignment.station === "pasta" || assignment.station === "board"))
      )
    ) {
      // Turn on the free floor before the last step. A cook turning at the dock
      // would swing the contents across the neighbouring range or shelving.
      const position: FloorPoint = [point[0] - 0.65 * Math.cos(yaw), point[1] - 0.65 * Math.sin(yaw)];
      if (this.walkMap.clear(position, point)) {
        const entry = apron && apron.task === approachKey
          ? apron
          : { task: approachKey!, at: position, facing: yaw, aligned: false };
        this.staffAprons.set(worker.id, entry);
        if (!entry.aligned) {
          point = entry.at;
          target = undefined;
        } else if (
          Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) <
            STAFF_FACING_WALK_MAX_M - 0.02
        ) {
          approachFacing = yaw;
        }
      }
    } else this.staffAprons.delete(worker.id);
    const traffic = this.traffic?.plan(worker.id, worker.position, point, yaw);
    // A cleared reservation resumes the worker's own approach. In particular the
    // P95 cook and a loaded arm dog need wider static aisles than the bare traffic map.
    const decision = traffic?.waitFor ? trafficDispatch(traffic, worker.position) : undefined;
    const dispatchKey = routeKey + "/" + (traffic?.revision ?? 0);
    if (decision && !decision.toGoal) {
      this.givingWay.add(worker.id);
      this.routes.set(worker.id, dispatchKey);
      this.docks.set(worker.id, point);
      this.ready.delete(worker.id);
      this.claimedTarget.delete(worker.id);
      this.intermediate.delete(worker.id);
      const cargo = assignment && b.cargo(assignment.id);
      const loaded = cargo && b.lots[cargo].holder === worker.id;
      if (worker.role === "cook") {
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x: decision.stand[0], y: decision.stand[1], yaw: decision.facing ?? decision.yaw },
          via: decision.via.map(([x, y]) => ({ x, y })),
          walk_facing_rad: decision.facing,
          activity: loaded || tool?.held ? "carry" : "walk",
          carry_hand: tool?.held || (loaded && b.lots[cargo].kg + 0.25 < HEAVY_DUAL_HAND_THRESHOLD_KG)
            ? "right"
            : "both",
          load: loaded
            ? { id: cargo, mass_kg: b.lots[cargo].kg + 0.25, size_m: [0.30, 0.22, 0.10] }
            : undefined,
        });
      } else {
        const heading = decision.facing ?? ctrl.robots.find((r) => r.id === worker.id)!.yaw_rad;
        ctrl.setTaskPath(
          worker.id,
          [...decision.via, decision.stand].map(([x, y]): Vec3 => [x, y, 0]),
          "Give way to " + traffic!.waitFor,
          { yaw: heading, toleranceM: 0.045 },
        );
      }
      return;
    }
    this.givingWay.delete(worker.id);
    const passStep = worker.role === "cook" && assignment?.station === "pass" && tool?.held &&
      Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) <
        STAFF_FACING_WALK_MAX_M - 0.02 &&
      this.walkMap.clear(worker.position, point);
    let route = passStep ? [point] : this.path(worker.position, point, worker);
    if (
      !passStep && assignment && yaw !== undefined &&
      Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) > 0.90
    ) {
      const cold = assignment.station === "cooler" || assignment.station === "freezer";
      // The open walk-in leaf projects more than a metre into the aisle. Line up the
      // cook's stride with the doorway while the leading foot is still beyond the free edge.
      const apron = cold && worker.role === "cook" ? 1.65 : 0.65;
      const forward: FloorPoint = [Math.cos(yaw), Math.sin(yaw)];
      const side: FloorPoint = [forward[1], -forward[0]];
      const loadedRange = worker.role === "arm-dog" && assignment.phase === "deliver" &&
        (assignment.station === "soup" || assignment.station === "pasta");
      // Turn an extended tray toward the range while still on the open side of the cabinet.
      // The last leg then falls inside the legged chassis's precision sidestep envelope.
      const fromSide = (worker.position[0] - point[0]) * side[0] + (worker.position[1] - point[1]) * side[1];
      const inset = loadedRange ? 0.32 : apron, along = loadedRange ? 0.48 * Math.sign(fromSide) : 0;
      const entry: FloorPoint = [
        point[0] - inset * forward[0] + along * side[0],
        point[1] - inset * forward[1] + along * side[1],
      ];
      if (this.walkMap.clear(entry, point)) {
        const toEntry = this.path(worker.position, entry, worker);
        if (toEntry.length) route = [...toEntry, point];
      }
    }
    if (!route.length) return;
    route = decision?.toGoal ? [...decision.via, point] : this.routeAroundCrew(worker, route);
    this.routes.set(worker.id, dispatchKey);
    this.docks.set(worker.id, point);
    this.ready.delete(worker.id);
    this.claimedTarget.delete(worker.id);
    this.intermediate.delete(worker.id);
    let aim = target;
    if (target && yaw !== undefined) {
      this.claimedTarget.set(worker.id, target);
      if (assignment && worker.role === "humanoid" && this.sinkPickup(assignment) && stage.step < 3) {
        const cargo = this.props.cargo.get(b.cargo(assignment.id)!)!;
        const inward = new Vector3(1, 0, 0).applyQuaternion(cargo.getWorldQuaternion(new Quaternion()));
        inward.y = 0;
        inward.normalize();
        const [back, up] = [[0.31, 0.18], [0.20, 0.10], [0.075, 0.003]][stage.step]!;
        // Follow the seated tray's own handling bar after it has turned during transport.
        aim = target.clone().addScaledVector(inward, -back!);
        aim.y += up!;
        this.intermediate.set(worker.id, aim);
      } else if (stage.step < 2) {
        const n = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
        const frontal = assignment?.id === "water" ||
          worker.role === "arm-dog" && assignment?.phase === "collect";
        aim = target.clone();
        aim.y += frontal ? (worker.role === "arm-dog" ? 0 : 0.015) : 0.14;
        if (stage.step === 0) {
          const pointWorld = new Vector3(point[0], aim.y, -point[1]);
          aim.copy(pointWorld).addScaledVector(n, worker.role === "arm-dog" ? 0.44 : 0.20);
          const rangeDelivery = worker.role === "cook" && assignment?.phase === "deliver" &&
            (assignment.station === "soup" || assignment.station === "pasta");
          if ((assignment?.id === "wash" && worker.role === "humanoid") || rangeDelivery) {
            // Line up on the working side of the fixture before extending. A loaded tray
            // otherwise sweeps into the neighboring stockpot when the cook leans forward.
            const sideways = target.clone().sub(pointWorld);
            sideways.y = 0;
            sideways.addScaledVector(n, -sideways.dot(n));
            aim.add(sideways);
          }
        } else if (frontal) aim.addScaledVector(n, -0.10);
        this.intermediate.set(worker.id, aim);
      }
    }
    if (worker.role === "cook") {
      const cargo = assignment && b.cargo(assignment.id);
      const holding = cargo && b.lots[cargo].holder === worker.id;
      if (holding && placing && aim && stage.step >= 2) {
        aim = aim.clone();
        aim.y -= 0.015;
      }
      const walkLength = route.reduce((total, p, i) => {
        const from = route[i - 1] ?? worker.position;
        return total + Math.hypot(p[0] - from[0], p[1] - from[1]);
      }, 0);
      this.crew.dispatch({
        staff_id: worker.id,
        seq: ++this.commandSeq,
        goal: { x: point[0], y: point[1], yaw },
        via: route.slice(0, -1).map((p) => ({ x: p[0], y: p[1] })),
        walk_facing_rad: walkLength <= STAFF_FACING_WALK_MAX_M - 0.02
          ? (passStep ? yaw : approachFacing)
          : undefined,
        activity: (holding || tool?.held) && !placing ? "carry" : assignment ? "prep" : "walk",
        carry_hand:
          tool?.held || (holding && (assignment?.station === "soup" || assignment?.station === "pasta" ||
              assignment?.station === "board") &&
              b.lots[cargo].kg + 0.25 < HEAVY_DUAL_HAND_THRESHOLD_KG)
            ? "right"
            : "both",
        gesture: stage.step < 2 || !assignment || assignment.phase === "deliver"
          ? "touch"
          : tool?.gesture ?? gestures[assignment.id] ?? "touch",
        free_hand: assignment?.id === "knife" ? "tuck" : undefined,
        work_point: aim ? { x: aim.x, y: -aim.z, z: aim.y } : undefined,
        load: holding && !placing
          ? { id: cargo, mass_kg: b.lots[cargo].kg + 0.25, size_m: [0.30, 0.22, 0.10] }
          : undefined,
      });
    } else {
      const atSameDock = priorDock && priorDock[0] === point[0] && priorDock[1] === point[1] &&
        Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) < 0.045 &&
        ctrl.isTaskDocked(worker.id);
      if (!atSameDock) {
        ctrl.setTaskPath(
          worker.id,
          route.map(([x, y]): Vec3 => [x, y, 0]),
          assignment ? b.label(assignment.id) : "Hold for service",
          assignment && yaw !== undefined
            ? {
              yaw,
              toleranceM:
                assignment.id === "wash" || this.sinkPickup(assignment) || this.coldPickup(assignment) ||
                  (worker.role === "humanoid" && assignment.phase === "deliver")
                  ? 0.008
                  : worker.role === "arm-dog"
                  ? 0.012
                  : 0.035,
            }
            : undefined,
        );
      }
    }
  }
  beforeStep(dt: number, packet: FleetPacket) {
    const b = this.batch;
    if (!b) return;
    this.stepSeconds = dt;
    this.props.update(b);
    const members = this.workers(packet);
    this.observeTraffic(dt, packet);
    b.advance(dt, members, "measured");
    this.props.update(b);
    for (const r of packet.robots) {
      const load = this.props.loadFor(b, r.id), vis = this.options.cadFleet.visuals.get(r.id);
      if (load && vis) {
        const offset = vis.container.worldToLocal(load.centre);
        this.options.controller.setPayload(r.id, load.kg, [offset.x, -offset.z, offset.y]);
      } else this.options.controller.setPayload(r.id, 0);
    }
    for (const w of members) this.direct(w, b.assignments.get(w.id));
    this.lastPanel = members;
    this.pending = this.crew.propose(dt);
  }
  private pose(packet: FleetPacket, advance: boolean) {
    const cad = this.options.cadFleet;
    cad.sync(packet.robots, packet.focal_robot, null, false);
    cad.group.updateMatrixWorld(true);
    if (!advance) return;
    for (const r of packet.robots) {
      const a = this.batch?.assignments.get(r.id);
      const dock = a && this.docks.get(r.id);
      const separation = dock
        ? Math.hypot(r.pose_blender_m.x - dock[0], r.pose_blender_m.y - dock[1])
        : Infinity;
      const atWork = !this.givingWay.has(r.id);
      const near = atWork && separation < 0.36;
      const target = this.intermediate.get(r.id) ?? this.claimedTarget.get(r.id);
      const carry = this.carryLocal.get(r.id), vis = cad.visuals.get(r.id);
      const withdraw = this.withdrawals.get(r.id);
      const releasing = this.releasing.get(r.id);
      // Hold the accepted joint configuration while backing away with the pan.
      // Resolving the same grip again can rotate the vessel into the faucet.
      if (withdraw && !withdraw.cleared && withdraw.index === withdraw.steps.length && carry) continue;
      const release = releasing?.retreatLocal && vis
        ? vis.container.localToWorld(releasing.retreatLocal.clone())
        : releasing?.target;
      if (release && cad.readToolFrame(r.id, this.at, new Quaternion())) {
        const delta = release.clone().sub(this.at).clampLength(0, 0.28 * this.stepSeconds);
        cad.setWorkTarget(r.id, this.at.clone().add(delta), 0.055, this.stepSeconds, releasing?.waistPitch);
        continue;
      }
      let requested = withdraw?.steps[withdraw.index] ??
        (near && target
          ? target
          : a?.phase === "deliver" && carry && vis
          ? vis.container.localToWorld(carry.clone())
          : null);
      const retrieve = this.sinkPickup(a) && r.archetype_id === "optimus";
      const alignPickup = r.archetype_id === "quad-arm" && a?.phase === "collect";
      const atShelf = r.archetype_id === "optimus" && this.coldPickup(a);
      if (
        (a?.id === "wash" || retrieve || atShelf || alignPickup) &&
        !this.options.controller.isTaskDocked(r.id)
      ) {
        requested = null;
      }
      if (
        retrieve && requested && (this.handStages.get(r.id)?.step ?? 0) > 0 &&
        cad.readToolFrame(r.id, this.at, new Quaternion())
      ) {
        const delta = requested.clone().sub(this.at).clampLength(0, 0.24 * this.stepSeconds);
        requested = this.at.clone().add(delta);
      }
      if (
        atWork && separation < 1.20 && a?.phase === "deliver" && withdraw?.cleared &&
        cad.readToolFrame(r.id, this.at, new Quaternion())
      ) {
        const delta = this.props.seatDelta(this.batch!, a, new Vector3());
        if (delta) {
          const overhead = a.station === "board" || a.station === "sink" ? 0.16 : 0.085;
          const docked = this.options.controller.isTaskDocked(r.id);
          if (!docked && carry && vis) {
            // Keep the accepted grasp tucked on its own shoulder while the chassis turns.
            const carryTarget = vis.container.localToWorld(carry.clone());
            delta.x = carryTarget.x - this.at.x;
            delta.z = carryTarget.z - this.at.z;
            delta.y = Math.max(carryTarget.y - this.at.y, delta.y + overhead);
          } else {
            // Clear the rim horizontally, then lower the accepted load onto the steel.
            if (a.station === "board") {
              // Present the washed vegetables on the near half of the 457 mm deep
              // cutting board. The tray centre stays over the board throughout lowering.
              const yaw = this.stations.board.yaw;
              delta.x -= 0.055 * Math.cos(yaw);
              delta.z += 0.055 * Math.sin(yaw);
            }
            // Lower continuously. Rotating a wrist around a loaded bar also moves the
            // tray centre; an on/off clearance here can alternate between lift and drop.
            const alignment = Math.min(1, Math.max(0, (Math.hypot(delta.x, delta.z) - 0.035) / 0.10));
            const height = alignment * alignment * (3 - 2 * alignment);
            delta.y += -0.008 + (overhead + 0.008) * height;
          }
          delta.clampLength(0, 0.24 * this.stepSeconds);
          requested = this.at.clone().add(delta);
        }
      }
      if (
        requested && withdraw?.steps[withdraw.index] && cad.readToolFrame(r.id, this.at, new Quaternion())
      ) {
        const delta = requested.clone().sub(this.at), distance = delta.length();
        if (distance > 0) {
          requested = this.at.clone().addScaledVector(delta, Math.min(1, 0.22 * this.stepSeconds / distance));
        }
      }
      const lowBoard = a?.station === "board" && a.phase === "deliver" && withdraw?.cleared &&
        r.archetype_id === "optimus" && this.options.controller.isTaskDocked(r.id);
      const stage = this.handStages.get(r.id);
      let opening = 0.024;
      if (alignPickup && target && stage) {
        // Insert the lower finger under the bar while the upper finger is open.
        // Sliding an already closed jaw against the cylinder catches its mounting steel.
        if (
          stage.step >= 2 && cad.readToolFrame(r.id, this.at, new Quaternion()) &&
          this.at.distanceTo(target) < 0.010
        ) stage.closing = true;
        if (!stage.closing) opening = 0.065;
      }
      cad.setWorkTarget(r.id, requested, opening, this.stepSeconds, lowBoard ? -0.32 : undefined);
    }
  }
  private accept(a: FleetPacket, b: FleetPacket) {
    const cad = this.options.cadFleet, prior = new Map<string, WorkGripSnapshot | undefined>();
    const intent = new Map<string, string>();
    for (const [worker, job] of this.batch!.assignments) {
      const cargo = this.batch!.cargo(job.id);
      const tool = this.props.tools.plan(this.batch!, job);
      if (tool) intent.set(worker, tool.toolId);
      else if (cargo) intent.set(worker, cargo);
      else if (job.id === "water") intent.set(worker, "pasta-filler");
      else if (job.id === "board-setup") intent.set(worker, "board-brush");
      else if (job.id === "wash") intent.set(worker, "rinse-sprayer");
    }
    for (const [id, release] of this.releasing) if (release.target) intent.set(id, release.object);
    const doorAt: Partial<Record<MealAssignment["station"], string>> = {
      cooler: "walkin_door",
      freezer: "freezer_door",
      combi: "combi_door",
      warmer: "warmer_door",
    };
    const openDoors = [...this.batch!.assignments.values()].flatMap((job) =>
      doorAt[job.station] ? [doorAt[job.station]!] : []
    );
    for (const [id, withdraw] of this.withdrawals) {
      const door = doorAt[withdraw.source], worker = this.lastPanel.find((w) => w.id === id);
      if (
        door && worker &&
        Math.hypot(worker.position[0] - withdraw.stance[0], worker.position[1] - withdraw.stance[1]) < 1.70
      ) openDoors.push(door);
    }
    this.contacts.setCuttingPair(this.props.cutContact(this.batch!));
    const accepted = this.contacts.resolve(
      cad,
      a,
      b,
      this.pending,
      (p, advance) => {
        this.pose(p, advance);
        if (!advance) { for (const r of a.robots) prior.set(r.id, cad.saveWorkGrip(r.id)); }
      },
      this.props.physical(this.batch!, this.pending),
      intent,
      this.stepSeconds,
      openDoors,
    );
    for (const [id, checkpoint] of prior) cad.restoreWorkGrip(id, checkpoint, accepted.get(id) ?? 0);
    for (const r of b.robots) {
      if (r.archetype_id === "quad-arm") {
        this.options.controller.setWorkArmCommand(
          r.id,
          this.batch!.assignments.has(r.id) || this.releasing.has(r.id)
            ? cad.readWorkArmCommand(r.id)
            : undefined,
        );
      }
    }
    for (const agent of this.contacts.last!.agents.values()) {
      for (const [id, pose] of Object.entries(agent.carried)) {
        this.props.accept(id, pose);
      }
    }
    if (this.contacts.last?.contacts.length) this.contactTicks++;
    for (const proposal of this.pending) {
      const r = this.contacts.last!.agents.get(proposal.staff_id);
      const fraction = r?.fraction ?? 0;
      this.crew.commitFraction(proposal.staff_id, fraction);
    }
    this.pending = [];
    return accepted;
  }
  afterStep(packet: FleetPacket) {
    if (!this.batch) return;
    this.people = this.crew.frames();
    const cook = this.props.tools.cutting &&
      this.people.find((person) =>
        person.phase === "working" && person.gesture === "chop" &&
        this.batch!.assignments.get(person.staff_id)?.id === "knife"
      );
    if (this.cuttingWorker && this.cuttingWorker !== (cook && cook.staff_id)) this.batch.cutting.endStroke();
    this.cuttingWorker = cook ? cook.staff_id : undefined;
    if (cook) {
      const knife = this.props.knife;
      this.batch.cutting.observe(
        cook.time_s,
        knife.socketWorld("blade_belly", this.blade.belly),
        knife.socketWorld("blade_heel", this.blade.heel),
        knife.socketWorld("blade_tip", this.blade.tip),
        this.contacts.bladeTouch(cook.staff_id)?.gap_m ?? null,
      );
    }
    const cad = this.options.cadFleet;
    this.pose(packet, false);
    const setDown = (id: string) => {
      const b = this.batch!, a = b.assignments.get(id);
      if (a?.phase !== "deliver" || this.withdrawals.get(id)?.cleared !== true) return false;
      const cargo = b.cargo(a.id);
      return Boolean(
        cargo && b.lots[cargo].holder === id && this.props.nearSeat(b, a) &&
          this.contacts.supportsPlacement(cargo, id, this.stations[a.station].fixture),
      );
    };
    for (const w of packet.robots) {
      if (this.releasing.get(w.id)?.target) {
        this.ready.set(w.id, false);
        continue;
      }
      const withdrawing = this.withdrawals.get(w.id);
      if (withdrawing && !withdrawing.cleared) {
        this.ready.set(w.id, false);
        continue;
      }
      const target = this.claimedTarget.get(w.id),
        via = this.intermediate.get(w.id),
        stage = this.handStages.get(w.id);
      const a = this.batch.assignments.get(w.id);
      const needsAlign = w.archetype_id === "quad-arm" && a?.phase === "collect" ||
        w.archetype_id === "optimus" && this.coldPickup(a);
      const atPickup = !needsAlign || this.options.controller.isTaskDocked(w.id);
      if (via && stage && atPickup && cad.readToolFrame(w.id, this.at, new Quaternion())) {
        if (this.sinkPickup(a) && w.archetype_id === "optimus") {
          if (this.at.distanceTo(via) < 0.012) stage.step++;
        } else if (target && this.at.distanceTo(target) < 0.04) stage.step = 2;
        else if (this.at.distanceTo(via) < 0.055) stage.step++;
      }
      this.ready.set(
        w.id,
        a?.phase === "deliver" ? setDown(w.id) : Boolean(
          !via && target && cad.workContactReached(w.id, target, 0.024) &&
            (a?.id !== "wash" || this.options.controller.isTaskDocked(w.id)),
        ),
      );
      if (a && this.ready.get(w.id)) {
        const item = a.phase === "deliver"
          ? this.batch.cargo(a.id)
          : a.id === "wash"
          ? "rinse-sprayer"
          : null;
        if (item) {
          this.releasing.set(w.id, {
            job: a.id,
            object: item,
            stance: [w.pose_blender_m.x, w.pose_blender_m.y],
            yaw: w.pose_blender_m.yaw,
            waistPitch: cad.saveWorkGrip(w.id)?.waistPitch,
          });
        }
      }
    }
    for (const f of this.people) {
      if (this.releasing.get(f.staff_id)?.target) {
        this.ready.set(f.staff_id, false);
        continue;
      }
      const withdrawing = this.withdrawals.get(f.staff_id);
      if (withdrawing && !withdrawing.cleared) {
        this.ready.set(f.staff_id, false);
        continue;
      }
      const a = this.batch.assignments.get(f.staff_id), target = this.claimedTarget.get(f.staff_id);
      if (!a || !target) {
        this.ready.delete(f.staff_id);
        continue;
      }
      const hand = f.sockets.pinch_grip_R;
      this.at.set(hand[0], hand[2], -hand[1]);
      const via = this.intermediate.get(f.staff_id), stage = this.handStages.get(f.staff_id);
      if (via && stage && this.at.distanceTo(via) < 0.065) stage.step++;
      const residual = f.audit.task_error_m.right;
      const touching = f.gesture === "touch"
        ? this.at.distanceTo(target) < 0.035
        : residual !== null && residual < 0.035 && this.at.distanceTo(target) < 0.16;
      const toolReady = via
        ? false
        : this.props.tools.observe(this.batch, a, f, Boolean(this.contacts.bladeTouch(f.staff_id)));
      this.ready.set(
        f.staff_id,
        a.phase === "deliver" ? setDown(f.staff_id) : (toolReady ?? (f.phase === "working" && touching)),
      );
      if (this.ready.get(f.staff_id)) {
        const item = a.phase === "deliver"
          ? this.batch.cargo(a.id)
          : a.id === "water"
          ? "pasta-filler"
          : a.id === "board-setup"
          ? "board-brush"
          : a.id === "knife"
          ? "prep-knife"
          : a.id === "wash"
          ? "rinse-sprayer"
          : null;
        if (item) {
          this.releasing.set(f.staff_id, {
            job: a.id,
            object: item,
            stance: [f.root.x, f.root.y],
            yaw: f.root.yaw,
          });
        }
      }
    }
  }
  syncVisuals() {
    if (!this.batch) return;
    this.staff?.sync(this.people);
    this.props.update(this.batch);
    this.panel?.update(
      this.batch,
      this.lastPanel,
      this.canAdvanceHeat(),
      this.contacts.last?.contacts.length ?? 0,
    );
  }
  private canAdvanceHeat() {
    return Boolean(
      this.batch && !this.options.clockHeld?.() && !this.batch.finished && !this.batch.assignments.size &&
        !this.releasing.size &&
        this.people.every((f) => f.speed_m_s < 0.02) &&
        this.options.controller.robots.every((r) => Math.hypot(...r.linear_vel_mps) < 0.02),
    );
  }
  /** Advance only unattended cooking while all workers and robots are parked. Stop at the next actionable job. */
  advanceCooking() {
    if (!this.canAdvanceHeat() || !this.batch) return 0;
    const before = this.batch.elapsedS, workers = this.workers(this.options.controller.snapshot());
    for (let i = 0; i < 900 && !this.batch.assignments.size && !this.batch.finished; i++) {
      this.batch.advance(1, workers, "measured");
    }
    const change = this.batch.elapsedS - before;
    this.heatOnlyS += change;
    this.panel?.update(
      this.batch,
      workers,
      this.canAdvanceHeat(),
      this.contacts.last?.contacts.length ?? 0,
      true,
    );
    return change;
  }
  snapshot() {
    if (!this.batch) return null;
    const b = this.batch;
    return {
      mode: b.mode,
      menu: b.menu,
      startAt: b.startAt,
      elapsedS: b.elapsedS,
      heatOnlyS: this.heatOnlyS,
      completed: b.history.map((entry) => entry.id),
      finished: b.finished,
      traffic: this.traffic?.snapshot(),
      releases: [...this.releasing.entries()].map(([id, r]) => ({
        id,
        object: r.object,
        exit: r.exit,
        target: r.target?.toArray(),
        hand: r.target && this.palm(id, this.at) ? this.at.toArray() : undefined,
      })),
      people: this.people.map((f) => ({
        id: f.staff_id,
        preset: f.preset,
        phase: f.phase,
        root: f.root,
        volumes: f.volumes.length,
      })),
      assignments: [...b.assignments.values()].map((a) => {
        const goal = this.docks.get(a.worker) ?? this.stations[a.station].approach,
          worker = this.lastPanel.find((w) => w.id === a.worker);
        const target = this.claimedTarget.get(a.worker),
          hand = new Vector3(),
          person = this.people.find((p) => p.staff_id === a.worker);
        let errorM: number | null = null;
        if (target) {
          if (person) {
            const h = person.sockets.pinch_grip_R;
            errorM = hand.set(h[0], h[2], -h[1]).distanceTo(target);
          } else if (this.options.cadFleet.readToolFrame(a.worker, hand, new Quaternion())) {
            errorM = hand.distanceTo(target);
          }
        }
        const motion = this.contacts.last?.agents.get(a.worker);
        const blocked = motion?.contacts.find((c) => !c.penetrating) ?? motion?.contacts[0];
        const cargo = b.cargo(a.id);
        return {
          ...a,
          handReady: this.ready.get(a.worker) === true,
          gripErrorM: errorM,
          cargoMotion: cargo ? this.contacts.cargoMotion(cargo) : undefined,
          accepted: motion?.fraction,
          blocking: blocked
            ? [blocked.a.link, blocked.b.agent ?? blocked.b.fixture, blocked.b.node ?? blocked.b.link]
            : null,
          goal,
          target: target?.toArray(),
          hand: errorM === null ? null : hand.toArray(),
          approachStage: this.handStages.get(a.worker)?.step,
          withdraw: this.withdrawals.get(a.worker)?.index,
          via: this.intermediate.get(a.worker)?.toArray(),
          goalDistanceM: worker
            ? Math.hypot(worker.position[0] - goal[0], worker.position[1] - goal[1])
            : null,
        };
      }),
      lots: b.lots,
      dishes: b.dishes,
      portions: {
        soup: b.portionsServed("soup"),
        pasta: b.portionsServed("pasta"),
        broccoli: b.portionsServed("broccoli"),
      },
      heatJ: b.soup.suppliedJ + b.pasta.suppliedJ,
      passHeatJ: b.soup.passHeatJ + b.pasta.passHeatJ + b.side.passHeatJ,
      temperaturesC: { soup: b.soup.temperatureC, pasta: b.pasta.temperatureC },
      lab: this.lab,
      side: b.menu === "soup-and-broccoli"
        ? {
          stage: b.side.stage,
          temperatureC: b.side.temperatureC,
          steamSeconds: b.side.steamSeconds,
          steamHeatJ: b.side.steamHeatJ,
          served: b.side.dishes,
          drainedKg: b.side.drainedKg,
          rindKg: b.side.rindKg,
        }
        : null,
      contacts: this.contacts.last?.contacts.slice(0, 12) ?? [],
      contactStats: this.contacts.last?.stats ?? null,
      contactTicks: this.contactTicks,
      cutting: this.people.map((f) => this.contacts.bladeTouch(f.staff_id)).find(Boolean) ?? null,
      carrotCuts: b.cutting.snapshot(),
      humanWorkS: b.humanWorkS,
      robotWorkS: b.robotWorkS,
      humanOnShiftS: b.humanOnShiftS,
      robotOnShiftS: b.robotOnShiftS,
      history: b.history,
    };
  }
  get running() {
    return this.batch !== null;
  }
  assertRobotCanChange(id: string) {
    const job = this.batch?.assignments.get(id);
    if (job?.phase === "deliver" || (job && this.props.tools.plan(this.batch!, job)?.held)) {
      throw new Error("Place the carried load before changing this robot");
    }
  }
  bodyChanged(id: string) {
    this.batch?.releaseWorker(id);
    this.handStages.delete(id);
    this.routes.delete(id);
    this.ready.delete(id);
    this.claimedTarget.delete(id);
    this.intermediate.delete(id);
    this.docks.delete(id);
    this.releasing.delete(id);
    this.withdrawals.delete(id);
    this.carryLocal.delete(id);
    this.loadedAisles.delete(id);
    this.givingWay.delete(id);
  }
  dispose() {
    this.stop();
    this.options.scene.remove(this.props.root);
    if (this.staff) this.options.scene.remove(this.staff.group);
  }
}
