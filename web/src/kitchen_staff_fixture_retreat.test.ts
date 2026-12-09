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
async function furnishedKitchen() {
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
  const packet = fleet.snapshot();
  const advance = (crew: KitchenStaffCrew, dt: number) => {
    const proposals = crew.propose(dt), original = staffProposal(proposals[0]!).links.foot_L!;
    const fraction = contacts.resolve(cad, packet, packet, proposals, () => {}, [], new Map(), dt, [], undefined,
      {pose: (actor, f) => crew.previewFraction(actor, f), physical: () => []}).get(id)!;
    const hit = contacts.last!.agents.get(id)!;
    crew.commitFraction(id, fraction);
    const posed = contacts.world.committedPose(id)!.links.foot_L!;
    return {fraction, hit, original, posed, next:crew.frames()[0]!};
  };
  return {contacts, advance};
}

function restoreCook(capture: CapturedShoe) {
  const crew = new KitchenStaffCrew(rigs);
  crew.dispatch({...capture.member.dispatch, preset:"p95", at:capture.member.state.root});
  const cook = crew["members"].get(id)!;
  Object.assign(cook, structuredClone(capture.member));
  Object.assign(cook.solved, structuredClone(capture.from));
  return crew;
}

for (const hz of [30, 32]) test(`the real P95 shoe plants clear of the prep table and walks to the board at ${hz} Hz`, async () => {
  const {contacts, advance:step} = await furnishedKitchen(), dt = 1 / hz;
  for (const capture of frames) {
    const {dispatch, state} = capture.member, goal = dispatch.goal, yaw = goal.yaw!;
    const apron = stride.turnOnApproach([goal.x - .65 * Math.cos(yaw), goal.y - .65 * Math.sin(yaw)], [goal.x, goal.y], narrow)!;
    expect(apron[1]).toBeCloseTo(13.048, 3);
    expect(stride.clear([goal.x,goal.y - .65], [goal.x,goal.y - .65])).toBe(false);
    expect(stride.clear(apron, apron)).toBe(true);
    const foot = staffAgentDef(id, capture.from.volumes).links.find(link => link.id === "foot_L")!.shapes[0]!;
    const rail = contacts.world.fixtureSolids(fixture).find(s => s.shape === capture.face)!;
    const restore = () => restoreCook(capture);
    const advance = (crew: KitchenStaffCrew) => {
      const result = step(crew, dt);
      return {...result, gap:solidGap(foot, result.posed, rail.solid, null).gap};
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

for (const hz of [30, 32]) test(`a late reroute keeps the P95 shoe within reach and still reaches the new stance at ${hz} Hz`, async () => {
  const {advance} = await furnishedKitchen(), dt = 1 / hz;
  const capture = frames.find(f => f.face === 4299)!;
  const {dispatch, state} = capture.member, {x, y, yaw} = state.root, board = dispatch.goal;
  expect(state.gait.swing).toBe("left");
  expect(state.gait.u).toBeGreaterThan(.99);
  const apron = stride.turnOnApproach([board.x, board.y - .65], [board.x, board.y], narrow)!;
  const turn = {x:apron[0], y:apron[1], yaw:board.yaw!};
  const back = {x:x-.18*Math.cos(yaw), y:y-.18*Math.sin(yaw), yaw};
  for (const stand of [turn, back]) {
    const crew = restoreCook(capture);
    crew.dispatch({staff_id:id, seq:dispatch.seq+1, goal:stand, activity:"walk", walk_facing_rad:stand === back ? yaw : undefined});
    // Refusing a proposal from the original scalar-stride capture must leave its feet and gait exactly as recorded.
    crew.propose(dt);
    crew.commitFraction(id, 0);
    expect(crew["members"].get(id)!.state.gait).toEqual(state.gait);
    let peakSoleSpeed = 0, peakSkate = 0, reached = false;
    for (let tick = 0; tick < 5*hz; tick++) {
      const {fraction, original, posed, next} = advance(crew, dt);
      expect(fraction).toBe(1);
      const [fromX, fromY, fromZ] = original.from.p;
      peakSoleSpeed = Math.max(peakSoleSpeed, Math.hypot(posed.p[0]-fromX, posed.p[1]-fromY, posed.p[2]-fromZ) * hz);
      peakSkate = Math.max(peakSkate, next.audit.stance_skate_m);
      expect(next.audit.stance_z_err_m).toBeLessThan(.001);
      if (next.phase === "standing" && Math.hypot(next.root.x-stand.x, next.root.y-stand.y) < .026) {
        reached = true;
        break;
      }
    }
    expect(peakSoleSpeed).toBeLessThan(4);
    expect(peakSkate).toBeLessThan(.001);
    expect(reached).toBe(true);
    if (stand !== turn) continue;
    // In the open aisle a small direction change early in swing should steer on this very tick.
    const along = {x:turn.x+.5, y:turn.y, yaw:0};
    crew.dispatch({staff_id:id, seq:dispatch.seq+2, goal:along, activity:"walk"});
    let steered = false;
    for (let tick = 0; tick < hz; tick++) {
      const moving = crew["members"].get(id)!;
      if (moving.state.gait.swing && moving.state.gait.u > .03 && moving.state.gait.u < .4 && moving.plan.speed > .15) {
        const before = moving.state.root;
        crew.dispatch({staff_id:id, seq:dispatch.seq+3, goal:{...along, y:along.y+.045}, activity:"walk"});
        const {fraction, next} = advance(crew, dt);
        expect(fraction).toBe(1);
        expect(next.root.x-before.x).toBeGreaterThan(.001);
        expect(next.root.y-before.y).toBeGreaterThan(0);
        steered = true;
        break;
      }
      advance(crew, dt);
    }
    expect(steered).toBe(true);
  }
}, 30000);
