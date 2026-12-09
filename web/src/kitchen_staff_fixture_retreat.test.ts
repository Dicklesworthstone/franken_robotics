import {expect, test} from "bun:test";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {KitchenStaffCrew, parseStaffManifest, type StaffRoot} from "./kitchen/kitchen_staff";
import {CommissaryFleetController, manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {ServiceContacts} from "./kitchen/meal_contacts";
import {KitchenWalkMap} from "./kitchen/meal_navigation";
import {shoeBlockedByFixture} from "./kitchen/meal_workcell";
import {interpolatePose, solidGap, SpatialContactWorld, staffAgentDef, staffProposal, type ContactPoint, type LinkMotion} from "./kitchen/spatial_contacts";

type Cook = KitchenStaffCrew["members"] extends Map<string, infer Member> ? Member : never;
interface CapturedShoe {
  time: number;
  face: number;
  witness: ContactPoint;
  member: Pick<Cook, "dispatch" | "state" | "plan" | "waypoints">;
  from: Pick<Cook["solved"], "volumes" | "sockets" | "handPoses">;
}
// Two cold Chromium steps on the way to the knife. The first catches the leg as the
// foot lands. The other catches the pitched sole under the rail as support changes.
const frames: CapturedShoe[] = await Bun.file(new URL("./kitchen/testdata/p95-board-shoe.json", import.meta.url)).json();
const directory = new URL("../static/kitchen/", import.meta.url);
const file = (name: string) => Bun.file(new URL(name, directory));
const model = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
const room = manifestFromKitchenFiles(await file("assets/commissary_catering_3200.site_metadata.json").json(), model);
const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
const narrow = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, .30, 1.85);
const stride = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, .66, 1.85, true);

test("only a rigid fixture limiting the cook's shoe calls for planting the feet", () => {
  const hit = frames[0]!.witness, id = hit.a.agent!;
  const blocked = (contacts: ContactPoint[], fraction = 0) => shoeBlockedByFixture({id, contacts, fraction});
  expect(blocked([hit])).toBe(true);
  expect(blocked([{...hit, a:hit.b, b:hit.a, normal:[-hit.normal[0],-hit.normal[1],-hit.normal[2]]}])).toBe(true);
  expect(blocked([])).toBe(false);
  expect(blocked([hit], 1)).toBe(false);
  expect(blocked([{...hit, compliant:true}])).toBe(false);
  expect(blocked([{...hit, normal:[0, 0, 1]}])).toBe(false);
  expect(blocked([{...hit, normal:[0, 0, -1]}])).toBe(true);
  expect(blocked([{...hit, a:{...hit.a, link:"forearm_L"}}])).toBe(false);
  expect(blocked([{...hit, b:{agent:"optimus-01", link:"left.toe", shape:0}}])).toBe(false);
});

const id = "chef-line", fixture = "fx_preptable_prep_1";
for (const hz of [30, 32]) test(`the real P95 shoe plants clear of the prep table and walks to the board at ${hz} Hz`, async () => {
  const loader = new GLTFLoader();
  const mesh = async (path: string) => (await loader.parseAsync(await file(path).arrayBuffer(), "")).scene;
  const [scene, equipment] = await Promise.all([
    mesh("assets/commissary_catering_3200.glb"), mesh("fixtures/equipment_contacts.glb"),
  ]);
  const {installEquipmentContacts} = await import(new URL("equipment.mjs", directory).href);
  installEquipmentContacts(scene, model, equipment);
  const contacts = new ServiceContacts(scene), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(room, "service");
  fleet.robots = [];
  const packet = fleet.snapshot(), dt = 1 / hz;
  for (const capture of frames) {
    const {dispatch, state} = capture.member, goal = dispatch.goal, yaw = goal.yaw!;
    const apron = stride.turnOnApproach([goal.x - .65 * Math.cos(yaw), goal.y - .65 * Math.sin(yaw)], [goal.x, goal.y], narrow)!;
    expect(apron[1]).toBeCloseTo(13.048, 3);
    expect(stride.clear([goal.x,goal.y - .65], [goal.x,goal.y - .65])).toBe(false);
    expect(stride.clear(apron, apron)).toBe(true);
    const foot = staffAgentDef(id, capture.from.volumes).links.find(link => link.id === "foot_L")!.shapes[0]!;
    const rail = contacts.world.fixtureSolids(fixture).find(s => s.shape === capture.face)!;
    const restore = () => {
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({...dispatch, preset:"p95", at:state.root});
      const cook = crew["members"].get(id)!;
      Object.assign(cook, structuredClone(capture.member));
      Object.assign(cook.solved, structuredClone(capture.from));
      return crew;
    };
    const advance = (crew: KitchenStaffCrew) => {
      const proposals = crew.propose(dt), original = staffProposal(proposals[0]!).links.foot_L!;
      const fraction = contacts.resolve(cad, packet, packet, proposals, () => {}, [], new Map(), dt, [], undefined,
        {pose: (actor, f) => crew.previewFraction(actor, f), physical: () => []}).get(id)!;
      const hit = contacts.last!.agents.get(id)!;
      crew.commitFraction(id, fraction);
      const posed = contacts.world.committedPose(id)!.links.foot_L!;
      return {fraction, hit, original, gap:solidGap(foot, posed, rail.solid, null).gap, next:crew.frames()[0]!};
    };
    const old = restore(), rejected = advance(old);
    expect(rejected.fraction).toBeLessThan(.98);
    expect(rejected.hit.contacts.some(c => c.a.link === "foot_L" && c.b.fixture === fixture && c.b.shape === capture.face)).toBe(true);
    expect(shoeBlockedByFixture(rejected.hit)).toBe(true);
    expect(rejected.gap).toBeGreaterThanOrEqual(0);
    if (capture.face === 5784) {
      // At 30 Hz both endpoints are clear. Halfway through its turn the actual capsule cuts through the rail.
      expect(solidGap(foot, interpolatePose(rejected.original, .5), rail.solid, null).gap).toBeLessThan(-.005);
      // This certificate applies to the convex capsule, regardless of which articulated link owns it.
      const other = new SpatialContactWorld({slideIterations:0});
      other.addFixture(fixture, [{shape:rail.solid}]);
      other.registerAgent({id:"manipulator", kind:"robot", links:[{id:"forearm", shapes:[foot]}]});
      const fraction = (motion: LinkMotion) => other.resolve([{id:"manipulator", root:motion, links:{forearm:motion}}])
        .agents.get("manipulator")!.fraction;
      expect(fraction(rejected.original)).toBeLessThan(.05);
      const inPlace = restore();
      inPlace.dispatch({staff_id:id, seq:dispatch.seq+1, goal:state.root, activity:"walk", walk_facing_rad:state.root.yaw});
      expect(fraction(staffProposal(inPlace.propose(dt)[0]!).links.foot_L!)).toBe(1);
      for (let i = 0; i < 100; i++) advance(old);
      expect(Math.hypot(old.frames()[0]!.root.x-state.root.x, old.frames()[0]!.root.y-state.root.y)).toBeLessThan(.001);
    } else {
      expect(solidGap(foot, rejected.original.to, rail.solid, null).gap).toBeLessThan(hz === 30 ? -.001 : .00025);
    }

    const crew = restore();
    // The recovery starts at the fraction actually committed by CCD, including a late strike at the leg.
    const stopped = advance(crew);
    expect(stopped.fraction).toBe(rejected.fraction);
    const at = stopped.next.root;
    let seq = dispatch.seq, peakSkate = 0, minimumClearance = Infinity;
    const walk = (to: StaffRoot, facing: number | undefined) => {
      crew.dispatch({staff_id:id, seq:++seq, goal:to, activity:"walk", walk_facing_rad:facing});
      for (let i = 0; i < 5*hz; i++) {
        const {fraction, gap, next} = advance(crew);
        expect(fraction).toBe(1);
        expect(next.audit.stance_z_err_m).toBeLessThan(.001);
        peakSkate = Math.max(peakSkate, next.audit.stance_skate_m);
        minimumClearance = Math.min(minimumClearance, gap);
        if (next.phase === "standing" && Math.hypot(next.root.x-to.x,next.root.y-to.y) < .035 &&
            Math.cos(next.root.yaw-to.yaw) > Math.cos(.05)) return next;
      }
      throw new Error(`P95 failed to reach ${JSON.stringify(to)} from captured face ${capture.face}`);
    };
    const planted = walk(at, at.yaw);
    expect(planted.root).toEqual(at);
    expect(minimumClearance).toBeGreaterThan(.001);
    walk({x:apron[0], y:apron[1], yaw}, undefined);
    const seated = walk({x:goal.x, y:goal.y, yaw}, yaw);
    expect(Math.hypot(seated.root.x-goal.x,seated.root.y-goal.y)).toBeLessThan(.026);
    expect(peakSkate).toBeLessThan(.001);
    expect(minimumClearance).toBeGreaterThan(0);
  }
}, 30000);
