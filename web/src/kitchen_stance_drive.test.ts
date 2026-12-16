import {beforeAll, expect, test} from "bun:test";
import {Matrix4, Quaternion, Vector3} from "three";
import {MeshoptDecoder} from "three/examples/jsm/libs/meshopt_decoder.module.js";
import {G1_JOINTS} from "./figures/g1_model";
import {frames, ownPlace} from "./figures/envelope";
import {optimus, OPTIMUS_GAIT} from "./figures/optimus";
import {addPack, solid} from "./figures/three-kit";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type RobotPacket} from "./kitchen/lie_fleet";
import {ARCHETYPE_CATALOG, gaitGroundRate, WET_FLOOR_MU} from "./kitchen/frankensim_physics";
import {SOLE_FLOOR_MARGIN_M, type FootContact} from "./kitchen/sole_contact";
import {articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, poseFromThreeMatrix, solidGap,
  SpatialContactWorld} from "./kitchen/spatial_contacts";
import {driveStance, nominalLegAngles, type LegSample} from "./kitchen/stance_drive";

beforeAll(async () => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});
const noPrediction = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
type Rig = NonNullable<ReturnType<KitchenCadFleet["visuals"]["get"]>>;
type Soles = {left: FootContact; right: FootContact};

function travel(a: Soles, b: Soles) {
  let length = 0, points = 0;
  for (const side of ["left", "right"] as const) {
    if (!a[side].nearFloor || !b[side].nearFloor) continue;
    length += b[side].stanceTravelM! - a[side].stanceTravelM!;
    points++;
  }
  return {length, points};
}

function motorPins(rig: Rig, side: "left" | "right") {
  // The eye mesh belongs to the parent link. Its clevis belongs to a separate
  // moving distal link. Measure their world-space separation in the actual scene.
  const hip = rig.posed.find(p => p.link.name === side + ".hip.pitch")!;
  const knee = rig.posed.find(p => p.link.name === side + ".knee")!;
  const ankle = rig.posed.find(p => p.link.name === side + ".ankle.roll")!;
  const eyes = [...hip.moving, ...knee.moving].filter(p => p.part.s === "ball" && p.part.span);
  expect(eyes.length).toBe(3);
  const clevis = [
    knee.node.localToWorld(new Vector3(-0.036, 0.034, 0)),
    ankle.node.localToWorld(new Vector3(-0.052, 0.012, -0.021)),
    ankle.node.localToWorld(new Vector3(-0.052, 0.012, 0.021)),
  ];
  return Math.max(...eyes.map(({mesh}, i) => mesh.getWorldPosition(new Vector3()).distanceTo(clevis[i]!)));
}

const limits = G1_JOINTS.filter(j => j.limit && /_hip_|_knee_|_ankle_/.test(j.name)).map(j => ({
  name: j.name.replace(/_joint$/, "").replaceAll("_", "."),
  sign: Math.sign(j.axis![0] || -j.axis![1] || j.axis![2]),
  ...j.limit!,
}));
// The bounded leg pose solve stops at 10 µm of endpoint error.
const FLOOR_TOLERANCE_M = 1e-5;

function humanoidRig(kind: "g1" | "optimus") {
  const id = kind + "-01", cad = new KitchenCadFleet();
  const robot = new CommissaryFleetController(BUILTIN_COMMISSARY, "service").snapshot().robots.find(r => r.id === id)!;
  cad.sync([robot], id, null, false);
  const rig = cad.visuals.get(id)!, def = articulatedRobotDef(id, rig.posed.map(p => p.link));
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(def);
  function pose(s: LegSample, tick: number) {
    Object.assign(robot.pose_blender_m, {x:s.x, y:s.y, z:s.z, yaw:s.yaw, roll:s.roll, pitch:s.pitch});
    Object.assign(robot.joints, {mech_clock_s:s.time, gait_phase:2*Math.PI*s.time, leg_angles_rad:s.angles,
      gait_blend:s.blend, impact_brace:s.brace});
    cad.sync([robot], id, null, false);
    cad.sampleAcceptedSoles(tick);
    rig.container.updateWorldMatrix(true, true);
    const links = Object.fromEntries(rig.posed.map(p => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)]));
    const gap = (a: string, ai: number, b: string, bi: number) => solidGap(
      def.links.find(l => l.id === a)!.shapes[ai]!, links[a]!,
      def.links.find(l => l.id === b)!.shapes[bi]!, links[b]!,
    ).gap;
    return {links, root:poseFromThreeMatrix(rig.modelRoot.matrixWorld), soles:rig.soles!.reading!, gap};
  }
  function sweep(a: ReturnType<typeof pose>, b: ReturnType<typeof pose>) {
    world.setAgentPose(id, a.root, a.links);
    const links = Object.fromEntries(Object.entries(a.links).map(([key, from]) => [key, {from, to:b.links[key]!}]));
    return world.resolve([{id, root:{from:a.root, to:b.root}, links}]).agents.get(id)!;
  }
  return {pose, sweep, dispose: () => cad.sync([], "", null, false)};
}

test.each([30, 32])("Optimus leaves loaded and planted feet out of a toe retreat at %i Hz (frob-o32eg)", hz => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "service"), id = "optimus-01";
  const robot = fleet.robots.find(r => r.id === id)!;
  const normal = [-.3918279151389352, 0, .92003852360533] as const;
  for (const leg of ["left.toe", "right.toe"]) {
    fleet.setPayload(id, 1.790408291);
    fleet.setLegContactRelief(id, {leg, normal});
    expect(robot.legContactRelief).toBeUndefined();
    fleet.setPayload(id, 0);
    fleet.setLegContactRelief(id, {leg, normal});
    expect(robot.legContactRelief).toEqual({leg, normal});
    fleet.setLegContactRelief(id, undefined);
    expect(robot.legContactRelief).toBeUndefined();
  }
  // Compare the complete motor command against ordinary walking on the same
  // accepted pose. Test each shoe only while its CAD sole is supporting it.
  const rig = humanoidRig("optimus"), dt = 1 / hz, speed = .52;
  let sample: LegSample = {x:2, y:2, z:0, yaw:0, roll:0, pitch:0, time:0, blend:1, brace:0};
  const planted = {left:0, right:0};
  for (let i = 0; i < 3 * hz; i++) {
    const {soles} = rig.pose(sample, i);
    const next = {...sample, x:sample.x + speed * dt, time:sample.time + dt * speed / ARCHETYPE_CATALOG.optimus!.nominal_speed_mps};
    const ordinary = driveStance("optimus", sample, next, dt, false);
    for (const side of ["left", "right"] as const) {
      if (!soles[side].nearFloor) continue;
      expect(driveStance("optimus", sample, next, dt, false, {leg:side + ".toe", normal})).toEqual(ordinary);
      planted[side]++;
    }
    sample = {...next, angles:ordinary};
  }
  expect(Math.min(planted.left, planted.right)).toBeGreaterThan(hz);
  rig.dispose();
});

test.each([30, 32])("Optimus exchanges support on the diagonal loaded produce carry at %i Hz", hz => {
  const rig = humanoidRig("optimus"), spec = ARCHETYPE_CATALOG.optimus!, dt = 1 / hz;
  // Measured kitchen-frame velocities from the loaded cooler-to-sink route, ticks 815–865.
  const vx = (5.50700678 - 5.52239912) * 30 / 50, vy = (6.43929273 - 6.04388300) * 30 / 50;
  const yawRate = (1.00773136 - 1.02864160) * 30 / 50;
  let sample: LegSample = {x:5.52239912, y:6.04388300, z:-.00019019, roll:.00004704, pitch:0,
    yaw:1.02864160, time:11.56505865, blend:1, brace:0};
  let highestSingleStanceTravel = 0, singleSupportTicks = 0, supportChanges = 0, lastSupport = "";
  for (let i = 1; i <= 4 * hz; i++) {
    const yaw = sample.yaw + yawRate * dt, mid = (yaw + sample.yaw) / 2;
    const sideSpeed = -Math.sin(mid) * vx + Math.cos(mid) * vy;
    const next = {...sample, x:sample.x + vx * dt, y:sample.y + vy * dt, yaw,
      time:sample.time + dt * gaitGroundRate(spec, Math.hypot(vx, vy), yawRate, sideSpeed) / spec.nominal_speed_mps};
    sample = {...next, angles:driveStance("optimus", sample, next, dt, false)};
    const {soles} = rig.pose(sample, i);
    if (i <= hz) continue; // Let both legs leave the initial authored posture.
    expect(Math.min(soles.left.floorGapM, soles.right.floorGapM)).toBeGreaterThanOrEqual(-1e-5);
    for (const side of ["left", "right"] as const) {
      const other = side === "left" ? "right" : "left";
      if (!soles[side].nearFloor || soles[other].floorGapM < .02 || soles[side].partialStance) continue;
      highestSingleStanceTravel = Math.max(highestSingleStanceTravel, soles[side].stanceTravelM!);
      if (side !== lastSupport) supportChanges++;
      lastSupport = side;
      singleSupportTicks++;
    }
  }
  expect(singleSupportTicks).toBeGreaterThan(hz);
  expect(supportChanges).toBeGreaterThan(3);
  expect(highestSingleStanceTravel).toBeLessThan(.0001);
  rig.dispose();
});

test.each([30, 32])("Optimus carries the tray through a simultaneous sidestep and turn at %i Hz", hz => {
  const rig = humanoidRig("optimus"), spec = ARCHETYPE_CATALOG.optimus!, dt = 1 / hz;
  // Body-frame velocity, turn rate and pelvis attitude from the loaded aisle turn.
  const forward = .75, sideSpeed = .127, yawRate = .58;
  const rate = gaitGroundRate(spec, Math.hypot(forward, sideSpeed), yawRate, sideSpeed) / spec.nominal_speed_mps;
  let sample: LegSample = {x:0, y:0, z:-.0006, yaw:0, roll:-.0066, pitch:-.0042, time:24.2323, blend:1, brace:0};
  let previous = rig.pose(sample, 0), groundedIntervals = 0, worstTravel = 0;
  for (let i = 1; i <= 4 * hz; i++) {
    const mid = sample.yaw + yawRate * dt / 2, c = Math.cos(mid), s = Math.sin(mid);
    const next = {...sample, x:sample.x + dt * (c * forward - s * sideSpeed),
      y:sample.y + dt * (s * forward + c * sideSpeed), yaw:sample.yaw + yawRate * dt, time:sample.time + rate * dt};
    sample = {...next, angles:driveStance("optimus", sample, next, dt, false)};
    const current = rig.pose(sample, i);
    if (i > hz) for (const side of ["left", "right"] as const) {
      const a = previous.soles[side], b = current.soles[side];
      expect(b.floorGapM).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
      if (Math.max(Math.abs(a.floorGapM), Math.abs(b.floorGapM)) > FLOOR_TOLERANCE_M) continue;
      worstTravel = Math.max(worstTravel, b.stanceTravelM! - a.stanceTravelM!);
      groundedIntervals++;
    }
    previous = current;
  }
  expect(groundedIntervals).toBeGreaterThan(2 * hz);
  expect(worstTravel).toBeLessThan(.0001);
  rig.dispose();
});

test("the loaded Optimus keeps toe clearance in mid-swing before selecting its landing", () => {
  // Kitchen camera frame 1781. The original swing retained 141.639 mm between
  // the left toe and right ankle. An early landing correction used 23 mm of
  // that space before a traction clip and eventually wedged the loaded legs.
  const rig = humanoidRig("optimus");
  const previous: LegSample = {x:7.164084803,y:12.312691962,z:-.000352400,yaw:1.317835809,
    roll:.000523741,pitch:-.000410009,time:63.148418493,blend:1,brace:0,angles:{
      "left.hip.yaw":.06624001, "left.hip.roll":.00113930, "left.hip.pitch":.02426809,
      "left.knee":-.55256098, "left.ankle.pitch":.52839173, "left.ankle.roll":-.00112057,
      "right.hip.yaw":-.14754221, "right.hip.roll":-.13503885, "right.hip.pitch":.59788975,
      "right.knee":-.65663793, "right.ankle.pitch":.10980621, "right.ankle.roll":.07258402,
    }};
  const next: LegSample = {x:7.161680185,y:12.320235110,z:-.000347839,yaw:1.322587494,
    roll:-.000979298,pitch:.000081401,time:63.204958557,blend:1,brace:0};
  next.angles = driveStance("optimus", previous, next, 1 / 30, false);
  const before = rig.pose(previous, 1781), after = rig.pose(next, 1782);
  expect(after.gap("left.toe", 0, "right.ankle.roll", 0)).toBeGreaterThan(.14);
  expect(rig.sweep(before, after).fraction).toBe(1);
  rig.dispose();
});

test("the loaded Optimus plants its trailing right shoe before the cooler aisle turn consumes its hip roll", () => {
  const rig = humanoidRig("optimus");
  // Accepted production packets 1803–1814, in kitchen x, y, height, yaw, roll, pitch, and gait seconds.
  // Tick 1803 is the last airborne frame on which the trailing foot can change its landing.
  const packets = [
    [7.151443787,12.482081597,-.000317166,1.338210137,-.001813048,.000385371,64.331831882],
    [7.148901425,12.489586801,-.000302731,1.339346330,-.002163670,.000603852,64.383662678],
    [7.146351166,12.497089443,-.000286554,1.340322684,-.002307485,.000734461,64.435285279],
    [7.148944685,12.505634867,-.000289289,1.321194868,.000556446,-.000461115,64.478346943],
    [7.147803009,12.514250111,-.000306334,1.319746566,.000298062,-.000751706,64.530022270],
    [7.145396252,12.521799004,-.000310809,1.321716108,-.000412915,-.000217673,64.582938523],
    [7.142975603,12.529343753,-.000305449,1.323450194,-.000897451,.000174310,64.635548089],
    [7.140544618,12.536885832,-.000294542,1.324503862,-.001197566,.000447411,64.687271394],
    [7.138106284,12.544425639,-.000281030,1.325406728,-.001352876,.000623902,64.738798276],
    [7.135661682,12.551963495,-.000266855,1.326172564,-.001398693,.000723571,64.790146672],
    [7.134743245,12.558984177,-.000252173,1.343011215,-.000447863,.000823818,64.842480907],
    [7.134392415,12.565857162,-.000237621,1.358255479,.000581115,.000849493,64.884435913],
  ] as const;
  const sample = ([x,y,z,yaw,roll,pitch,time]: typeof packets[number]): LegSample =>
    ({x,y,z,yaw,roll,pitch,time,blend:1,brace:0});
  let previous = sample(packets[0]);
  previous.angles = {
    "left.hip.yaw":-.13086764, "left.hip.roll":-.16464965, "left.hip.pitch":.00701971,
    "left.knee":-.40826996, "left.ankle.pitch":.40101393, "left.ankle.roll":.16458384,
    "right.hip.yaw":-.00230996, "right.hip.roll":-.13783316, "right.hip.pitch":.37856172,
    "right.knee":-.60847262, "right.ankle.pitch":.24798301, "right.ankle.roll":.13785383,
  };
  let last = rig.pose(previous, 1803).soles;
  for (let i = 1; i < packets.length; i++) {
    const tick = 1803 + i, next = sample(packets[i]!);
    // Measured native traction clips on 1806 and 1807 precede the dry single support.
    next.angles = driveStance("optimus", previous, next, 1 / 30, tick === 1806 || tick === 1807);
    const current = rig.pose(next, tick).soles;
    if (tick >= 1809) {
      expect(current.left.floorGapM).toBeGreaterThan(.003);
      expect(Math.abs(current.right.floorGapM)).toBeLessThan(FLOOR_TOLERANCE_M);
      expect(Math.abs(current.right.stanceTravelM! - last.right.stanceTravelM!)).toBeLessThan(FLOOR_TOLERANCE_M);
    }
    previous = next;
    last = current;
  }
  rig.dispose();
});

test("the loaded Optimus backtracks its rate-limited swing solve so single support clears the +0.145 hip-roll stop (frob-uuwxh 1995)", () => {
  const rig = humanoidRig("optimus");
  // Verbatim accepted production packets 1961–2002 [tick, x, y, z, yaw, roll, pitch, time, dt, slip].
  // Without backtracking in reach(), tick 1962 oscillated left.hip.roll to +0.1414 rad, landed at
  // +0.1281 rad after traction clips 1964–1967, and slid 2.019 mm/tick at tick 1995 in single support.
  const packets = [
    [1961,7.098800897,13.475563183,-0.000268224,1.222803476,-0.00084918,-0.000689773,72.228749101,0,1],
    [1962,7.103358583,13.479869342,-0.000261339,1.212677089,0.000437289,-0.000588527,72.275358308,0.03333333,0],
    [1964,7.108480299,13.490946841,-0.000259135,1.239996509,0.000238503,-0.000764224,72.403705177,0.06666667,1],
    [1965,7.109819334,13.49708593,-0.000262664,1.26350054,-0.000916889,-0.000910937,72.45505253,0.03333333,1],
    [1967,7.118999684,13.506890266,-0.000285508,1.306355832,0.000977313,-0.000782537,72.593820885,0.06666667,1],
    [1968,7.121679851,13.512858686,-0.000283361,1.333026749,0.000385166,-0.00091359,72.641905838,0.03333333,0],
    [1970,7.126818464,13.525345066,-0.000260731,1.358445196,-0.000457972,-0.001160502,72.70170722,0.06666667,0],
    [1971,7.129849841,13.531527269,-0.000246446,1.369489249,-0.000420354,-0.001173093,72.736439184,0.03333333,0],
    [1973,7.13544498,13.544103653,-0.000219538,1.376678699,-0.000540043,-0.001092217,72.781969618,0.06666667,0],
    [1974,7.138370648,13.550375816,-0.000208222,1.379871022,-0.000467117,-0.001000937,72.806166592,0.03333333,0],
    [1976,7.143714059,13.563029452,-0.000190493,1.378556899,-0.000566208,-0.00077992,72.841874832,0.06666667,0],
    [1977,7.146361322,13.569359866,-0.000183932,1.378078514,-0.000569994,-0.000664265,72.859130716,0.03333333,0],
    [1979,7.151198576,13.582099421,-0.000174471,1.373353744,-0.000725592,-0.000447337,72.892558612,0.06666667,0],
    [1980,7.153533586,13.58848291,-0.000171205,1.371396089,-0.000768166,-0.000353654,72.907466877,0.03333333,0],
    [1981,7.15571385,13.594893397,-0.000168672,1.368434638,-0.000850472,-0.00027026,72.921602063,0.03333333,0],
    [1982,7.157824068,13.601316645,-0.000166727,1.365798062,-0.000908182,-0.000199256,72.934235337,0.03333333,0],
    [1983,7.159871396,13.607751692,-0.000165251,1.363454431,-0.000941647,-0.000140109,72.945519563,0.03333333,0],
    [1984,7.161801,13.614208974,-0.000164136,1.360657611,-0.000988087,-0.000091197,72.956751945,0.03333333,0],
    [1985,7.163664407,13.620679633,-0.000163299,1.358164421,-0.001011836,-0.000052559,72.967974659,0.03333333,0],
    [1986,7.165468197,13.627162642,-0.000162678,1.355944984,-0.001014656,-0.000022877,72.979190111,0.03333333,0],
    [1987,7.167183018,13.633663973,-0.00016222,1.353556853,-0.001019593,-4.52e-7,72.990396254,0.03333333,0],
    [1988,7.168840287,13.640177904,-0.000161885,1.351429155,-0.001007714,0.000015392,73.001598668,0.03333333,0],
    [1989,7.170445373,13.646703482,-0.000161644,1.34953624,-0.000981458,0.000025889,73.012798803,0.03333333,0],
    [1990,7.171982587,13.653244087,-0.000161474,1.347611944,-0.000955449,0.000032327,73.023996838,0.03333333,0],
    [1991,7.173471244,13.659795966,-0.000161357,1.345900613,-0.000919733,0.00003539,73.035194958,0.03333333,0],
    [1992,7.174915406,13.666358321,-0.00016128,1.344381239,-0.000876546,0.000035933,73.046393931,0.03333333,0],
    [1993,7.176306851,13.672933002,-0.000161234,1.342893751,-0.000834957,0.000034759,73.057594446,0.03333333,0],
    [1994,7.177657348,13.679517582,-0.000161212,1.341575042,-0.000789695,0.000032324,73.068797193,0.03333333,0],
    [1995,7.178969776,13.686111449,-0.000161208,1.340408405,-0.000742347,0.000029109,73.080002543,0.03333333,0],
    [1996,7.180240123,13.69271553,-0.000161217,1.339300363,-0.000698142,0.000025527,73.09121113,0.03333333,0],
    [1997,7.18147527,13.699328332,-0.000161238,1.338322854,-0.000654287,0.000021804,73.102423072,0.03333333,0],
    [1998,7.182677115,13.705949423,-0.000161268,1.337462876,-0.000611678,0.000018153,73.113638548,0.03333333,0],
    [1999,7.18384339,13.712579331,-0.000161304,1.336661646,-0.000573309,0.000014736,73.124858059,0.03333333,0],
    [2000,7.184978245,13.719217115,-0.000161346,1.335959884,-0.000537357,0.000011621,73.136081556,0.03333333,0],
    [2001,7.186082826,13.725862497,-0.000161392,1.335347573,-0.000504158,0.000008865,73.147309151,0.03333333,0],
    [2002,7.187155817,13.732515777,-0.000161443,1.334788217,-0.000475252,0.000006495,73.15854123,0.03333333,0],
  ] as const;
  const sample = ([,x,y,z,yaw,roll,pitch,time]: typeof packets[number]): LegSample =>
    ({x,y,z,yaw,roll,pitch,time,blend:1,brace:0});
  const startAngles = {
    "left.hip.yaw":0.03912663,"left.hip.roll":0.05472965,"left.hip.pitch":-0.03971524,
    "left.knee":-0.47248852,"left.ankle.pitch":0.45002183,"left.ankle.roll":-0.05474051,
    "right.hip.yaw":-0.03496546,"right.hip.roll":-0.01106303,"right.hip.pitch":0.27946414,
    "right.knee":-0.69793398,"right.ankle.pitch":0.41848824,"right.ankle.roll":0.0110744,
  };
  const replay = (override1962?: Record<string, number>) => {
    let previous: LegSample = {...sample(packets[0]), angles: {...startAngles}};
    let prevPose = rig.pose(previous, packets[0][0]);
    let peakSingleLift = 0, maxSingleSlide = 0, maxRoll = -Infinity, minShoeGap = Infinity, worstSweep = 1;
    for (let i = 1; i < packets.length; i++) {
      const row = packets[i]!, [tick,,,,,,,, dt, slip] = row;
      const next = sample(row);
      next.angles = tick === 1962 && override1962 ? {...override1962} : driveStance("optimus", previous, next, dt, slip === 1);
      const curPose = rig.pose(next, tick);
      if (tick === 1962 && !override1962) expect(next.angles["left.hip.roll"]!).toBeLessThan(0.05);
      if (tick === packets[i - 1]![0] + 1) worstSweep = Math.min(worstSweep, rig.sweep(prevPose, curPose).fraction);
      minShoeGap = Math.min(minShoeGap, curPose.gap("left.ankle.roll", 0, "right.ankle.roll", 0),
        curPose.gap("left.toe", 0, "right.ankle.roll", 0), curPose.gap("left.ankle.roll", 0, "right.toe", 0));
      if (tick >= 1980 && tick <= 2002) {
        if (!override1962 || tick <= 2001) expect(Math.abs(curPose.soles.left.floorGapM)).toBeLessThan(FLOOR_TOLERANCE_M);
        peakSingleLift = Math.max(peakSingleLift, curPose.soles.right.floorGapM);
        maxRoll = Math.max(maxRoll, next.angles["left.hip.roll"]!);
        if (tick === packets[i - 1]![0] + 1 && prevPose.soles.left.nearFloor && curPose.soles.left.nearFloor) {
          maxSingleSlide = Math.max(maxSingleSlide, curPose.soles.left.stanceTravelM! - prevPose.soles.left.stanceTravelM!);
        }
      }
      previous = next;
      prevPose = curPose;
    }
    return {peakSingleLift, maxSingleSlide, maxRoll, minShoeGap, worstSweep};
  };
  const clean = replay();
  expect(clean.peakSingleLift).toBeGreaterThan(0.05);
  expect(clean.maxRoll).toBeLessThan(0.05);
  expect(clean.maxSingleSlide).toBeLessThan(FLOOR_TOLERANCE_M);
  expect(clean.minShoeGap).toBeGreaterThan(0.10);
  expect(clean.worstSweep).toBe(1);
  // Negative control: injecting the old oscillating tick-1962 angles reproduces +0.145 saturation and >1.5 mm dry slide.
  const corrupted = replay({
    "left.hip.yaw":0.14576667,"left.hip.roll":0.14141,"left.hip.pitch":0.1603,
    "left.knee":-0.73916667,"left.ankle.pitch":0.4305,"left.ankle.roll":-0.073,
    "right.hip.yaw":-0.02483,"right.hip.roll":-0.0049,"right.hip.pitch":0.198,
    "right.knee":-0.556,"right.ankle.pitch":0.358,"right.ankle.roll":0.0049,
  });
  expect(corrupted.maxRoll).toBeCloseTo(0.145, 4);
  expect(corrupted.maxSingleSlide).toBeGreaterThan(0.0015);
  rig.dispose();
});

test("the loaded Optimus exchanges double support cleanly before its trailing hip roll drags on dry floor (frob-uuwxh 2290)", () => {
  const rig = humanoidRig("optimus");
  // Verbatim accepted production packets 2280–2294 [tick, x, y, z, yaw, roll, pitch, time, dt].
  // Right lands at tick 2281–2282; left approaches +0.145 rad at tick 2288–2289 and previously dragged 1.96/3.90/3.87 mm.
  const packets = [
    [2280,7.459884626,15.580179753,-0.000162872,1.444527245,0.000234727,3.06e-7,78.633614682,0],
    [2281,7.461797503,15.586711035,-0.000162944,1.445368228,0.00022814,3.84e-7,78.647633038,0.03333333],
    [2282,7.46372478,15.593241416,-0.000163017,1.446266808,0.000220676,4.46e-7,78.66196912,0.03333333],
    [2283,7.465665648,15.59977109,-0.000163092,1.447219387,0.000212486,4.91e-7,78.676612834,0.03333333],
    [2284,7.467619279,15.606300253,-0.000163167,1.448222682,0.0002037,5.24e-7,78.691553972,0.03333333],
    [2285,7.469584826,15.612829095,-0.000163243,1.449273688,0.000194426,5.46e-7,78.706782247,0.03333333],
    [2286,7.47156143,15.619357811,-0.000163318,1.450369653,0.000184759,5.59e-7,78.722287319,0.03333333],
    [2288,7.475545001,15.63241553,-0.000163469,1.452679126,0.000164878,5.6e-7,78.75408423,0.06666667],
    [2289,7.477549823,15.638944945,-0.000163544,1.453892454,0.000154505,5.54e-7,78.770356121,0.03333333],
    [2290,7.478800242,15.645531693,-0.000163457,1.463374108,-0.000307615,0.000019274,78.788764189,0.03333333],
    [2291,7.480128799,15.652120725,-0.000163256,1.47207981,-0.000570485,0.000028875,78.807819066,0.03333333],
    [2292,7.481526665,15.658713332,-0.000163028,1.480087211,-0.000686237,0.000032044,78.82745753,0.03333333],
    [2293,7.481770869,15.665275122,-0.00016259,1.50047268,-0.001411521,0.000107174,78.857419267,0.03333333],
    [2294,7.482181234,15.671850078,-0.00016202,1.519010246,-0.001753158,0.000141275,78.881665971,0.03333333],
  ] as const;
  const sample = ([,x,y,z,yaw,roll,pitch,time]: typeof packets[number]): LegSample =>
    ({x,y,z,yaw,roll,pitch,time,blend:1,brace:0});
  const rates: Record<string, number> = {"hip.yaw":3.2, "hip.roll":4.5, "hip.pitch":6, knee:8, "ankle.pitch":6, "ankle.roll":4.5};
  let previous: LegSample = {
    ...sample(packets[0]),
    angles: {
      "left.hip.yaw":0.22007322,"left.hip.roll":0.10143657,"left.hip.pitch":0.21016667,
      "left.knee":-0.59628873,"left.ankle.pitch":0.38607183,"left.ankle.roll":-0.10143082,
      "right.hip.yaw":-0.00049525,"right.hip.roll":-0.04131831,"right.hip.pitch":0.48048754,
      "right.knee":-0.4915904,"right.ankle.pitch":0.02664687,"right.ankle.roll":0.04132215,
    },
  };
  let prevPose = rig.pose(previous, 2280);
  let saved2288: LegSample | undefined, saved2289: LegSample | undefined;
  let maxRate = 0, maxDrySlide = 0, minShoeGap = Infinity;
  for (let i = 1; i < packets.length; i++) {
    const row = packets[i]!, [tick,,,,,,,, dt] = row, next = sample(row);
    next.angles = driveStance("optimus", previous, next, dt, false);
    for (const [name, ang] of Object.entries(next.angles)) {
      maxRate = Math.max(maxRate, Math.abs(ang - previous.angles![name]!) / (rates[name.slice(name.indexOf(".") + 1)]! * dt));
    }
    if (tick === 2288) saved2288 = {...next, angles: {...next.angles}};
    if (tick === 2289) saved2289 = {...next, angles: undefined};
    if (tick >= 2289 && tick <= 2291) {
      let last = prevPose;
      for (let sub = 1; sub <= 8; sub++) {
        const f = sub / 8;
        const angles = Object.fromEntries(Object.entries(next.angles).map(([k, v]) => [k, previous.angles![k]! + f * (v - previous.angles![k]!)]));
        const part = rig.pose({
          ...previous, angles,
          x: previous.x + f * (next.x - previous.x), y: previous.y + f * (next.y - previous.y), z: previous.z + f * (next.z - previous.z),
          yaw: previous.yaw + f * (next.yaw - previous.yaw), roll: previous.roll + f * (next.roll - previous.roll),
          pitch: previous.pitch + f * (next.pitch - previous.pitch), time: previous.time + f * (next.time - previous.time),
        }, tick * 10 + sub);
        expect(rig.sweep(last, part).fraction).toBe(1);
        if (tick === 2289) expect(part.soles.left.floorGapM).toBeGreaterThan(last.soles.left.floorGapM);
        else expect(part.soles.left.floorGapM).toBeGreaterThan(SOLE_FLOOR_MARGIN_M);
        last = part;
      }
      prevPose = rig.pose(previous, tick - 1);
    }
    const curPose = rig.pose(next, tick);
    minShoeGap = Math.min(minShoeGap, curPose.gap("left.ankle.roll", 0, "right.ankle.roll", 0),
      curPose.gap("left.toe", 0, "right.ankle.roll", 0), curPose.gap("left.ankle.roll", 0, "right.toe", 0));
    if (tick === packets[i - 1]![0] + 1) {
      expect(rig.sweep(prevPose, curPose).fraction).toBe(1);
      for (const side of ["left", "right"] as const) {
        if (prevPose.soles[side].nearFloor && curPose.soles[side].nearFloor) {
          maxDrySlide = Math.max(maxDrySlide, curPose.soles[side].stanceTravelM! - prevPose.soles[side].stanceTravelM!);
        }
      }
    }
    if (tick >= 2282) expect(Math.abs(curPose.soles.right.floorGapM)).toBeLessThan(FLOOR_TOLERANCE_M);
    if (tick >= 2289) expect(curPose.soles.left.floorGapM).toBeGreaterThan(SOLE_FLOOR_MARGIN_M);
    previous = next;
    prevPose = curPose;
  }
  expect(maxRate).toBeLessThanOrEqual(1.000001);
  expect(maxDrySlide).toBeLessThan(FLOOR_TOLERANCE_M);
  expect(minShoeGap).toBeGreaterThan(0.14);
  // Wet/traction-clip control: losing traction at 2288→2289 keeps open-loop hip yaw and measurable near-floor travel.
  const clipped = driveStance("optimus", saved2288!, saved2289!, 1 / 30, true);
  const beforeGait = nominalLegAngles("optimus", {...saved2288!, angles: undefined}), nextGait = nominalLegAngles("optimus", saved2289!);
  for (const joint of ["left.hip.yaw", "right.hip.yaw"] as const) {
    expect(clipped[joint]! - saved2288!.angles![joint]!).toBeCloseTo(nextGait[joint]! - beforeGait[joint]!, 10);
  }
  const wetFrom = rig.pose(saved2288!, 3288), wetTo = rig.pose({...saved2289!, angles: clipped}, 3289);
  expect(wetTo.soles.left.nearFloor).toBe(true);
  expect(wetTo.soles.left.stanceTravelM! - wetFrom.soles.left.stanceTravelM!).toBeGreaterThan(0.004);
  rig.dispose();
});

test("Optimus keeps its articulated shoe on the slab when a loaded reverse step clips traction", () => {
  const rig = humanoidRig("optimus"), dt = 1 / 30;
  // Accepted carrier motors and pelvis at tick 387. The reverse-to-turn command at 388
  // exhausted traction, with the right knee at full extension and the toe changing pitch.
  const previous: LegSample = {x:5.8086716205, y:2.9163481785, z:-.00011879464, yaw:-3.1415577572,
    roll:.00000032547, pitch:-.0043704731, time:4.4653316527, blend:.10490172329/.14, brace:0, angles:{
      "left.hip.yaw":-.00005484045,"left.hip.roll":.00082679378,"left.hip.pitch":.08722663373,
      "left.knee":-.55627021196,"left.ankle.pitch":.46904398617,"left.ankle.roll":-.00082655411,
      "right.hip.yaw":.00071561997,"right.hip.roll":-.00182405270,"right.hip.pitch":.34459822401,
      "right.knee":0,"right.ankle.pitch":-.34460196585,"right.ankle.roll":.00182092518,
    }};
  const next: LegSample = {x:5.8057973671, y:2.9164184055, z:-.00011222831, yaw:3.1008374438,
    roll:.00004950195, pitch:-.00756199606, time:4.5361737352, blend:.84449780091, brace:0};
  const motors = driveStance("optimus", previous, next, dt, true);
  rig.pose(previous, 387);
  const {soles} = rig.pose({...next, angles:motors}, 388);
  expect(Math.abs(soles.right.floorGapM)).toBeLessThan(.00001);
  expect(soles.left.floorGapM).toBeGreaterThanOrEqual(-.00001);
  // Friction cannot steer a saturated hip yaw towards an artificial planted target.
  const yawMotor = optimus(false).links.find(l => l.name === "right.hip.yaw")!;
  const authoredYaw = (s: LegSample) => yawMotor.turn!(0) + s.blend * (yawMotor.turn!(s.time) - yawMotor.turn!(0));
  expect(motors["right.hip.yaw"]).toBeCloseTo(previous.angles!["right.hip.yaw"]! + authoredYaw(next) - authoredYaw(previous), 8);
  rig.dispose();
});

test("the loaded Optimus preserves ground contact when its scheduled swing begins during sink braking", () => {
  const rig = humanoidRig("optimus");
  // Two successive cold Chrome frames with both shoes on the slab and both traction substeps accepted.
  const a: LegSample = {x:2.2770688918, y:18.1943537384, z:-.00011461439, yaw:1.5707978214,
    roll:.00002995049, pitch:.00101623268, time:95.3035123786, blend:.1153277618/.14, brace:0, angles:{
      "left.hip.yaw":.0028361665,"left.hip.roll":.0016303732,"left.hip.pitch":-.0328035217,
      "left.knee":-.4305588069,"left.ankle.pitch":.4447881447,"left.ankle.roll":-.0016259335,
      "right.hip.yaw":.0003531446,"right.hip.roll":.0008160466,"right.hip.pitch":.4073235661,
      "right.knee":-.6035628478,"right.ankle.pitch":.1962407997,"right.ankle.roll":-.0008158462,
    }};
  const b: LegSample = {x:2.2769345698, y:18.1979648718, z:-.00011118350, yaw:1.5707977018,
    roll:.00004321743, pitch:.00140284062, time:95.3095350965, blend:.1084089231/.14, brace:0};
  const before = rig.pose(a, 3483);
  const after = rig.pose({...b, angles:driveStance("optimus", a, b, 1/30, false)}, 3484);
  for (const side of ["left","right"] as const) {
    expect(Math.abs(before.soles[side].floorGapM)).toBeLessThan(FLOOR_TOLERANCE_M);
    expect(Math.abs(after.soles[side].floorGapM)).toBeLessThan(FLOOR_TOLERANCE_M);
    expect(after.soles[side].stanceTravelM!).toBeLessThan(.0001);
  }
  expect(rig.sweep(before, after).fraction).toBe(1);
  rig.dispose();
});

test("G1 exchanges support before its loaded leg crosses the other leg during sideways steps and dock turns", () => {
  const spec = ARCHETYPE_CATALOG.g1!, dt = 1 / 32, rig = humanoidRig("g1");
  for (const [forward, sideSpeed, turn] of [[0, .24, 0], [.10, .24, 1.5]] as const) for (const sign of [-1, 1]) {
    let sample: LegSample = {x:0,y:0,z:0,yaw:0,roll:0,pitch:0,time:0,blend:1,brace:0};
    let previous = rig.pose(sample, 0), closest = Infinity, largestTravel = 0, highestRate = 0, supportTicks = 0;
    let lowestSole = Math.min(previous.soles.left.floorGapM, previous.soles.right.floorGapM);
    for (let i = 1; i < 80; i++) {
      const heading = sample.yaw + sign * turn * dt / 2, c = Math.cos(heading), s = Math.sin(heading);
      const next = {...sample, x:sample.x + dt*(forward*c-sign*sideSpeed*s), y:sample.y + dt*(forward*s+sign*sideSpeed*c),
        yaw:sample.yaw + dt*sign*turn,
        time:sample.time + dt*gaitGroundRate(spec, Math.hypot(forward, sideSpeed), sign*turn, sign*sideSpeed)/spec.nominal_speed_mps};
      const motors = driveStance("g1", sample, next, dt, false);
      if (sample.angles) for (const {name,velocity} of limits) {
        highestRate = Math.max(highestRate, Math.abs(motors[name]! - sample.angles[name]!) / (dt*velocity));
      }
      sample = {...next, angles:motors};
      const current = rig.pose(sample, i);
      lowestSole = Math.min(lowestSole, current.soles.left.floorGapM, current.soles.right.floorGapM);
      expect(rig.sweep(previous, current).fraction).toBe(1);
      for (const side of ["left","right"] as const) {
        const other = side === "left" ? "right" : "left";
        closest = Math.min(closest, current.gap(side+".knee", 0, other+".hip.yaw", 1),
          current.gap(side+".ankle.roll", 0, other+".ankle.roll", 0));
        const a = previous.soles[side], b = current.soles[side];
        if (a.nearFloor && b.nearFloor && a.stanceTravelM !== null && b.stanceTravelM !== null) {
          largestTravel = Math.max(largestTravel, b.stanceTravelM-a.stanceTravelM);
          supportTicks++;
        }
      }
      previous = current;
    }
    expect(closest).toBeGreaterThan(.03);
    expect(lowestSole).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
    expect(supportTicks).toBeGreaterThan(50);
    expect(largestTravel).toBeLessThan(.002);
    expect(highestRate).toBeLessThanOrEqual(1.000001);
  }
  rig.dispose();
}, 30000);

test("G1 clears the pelvis motor cover while turning away from the stockpot", () => {
  const rig = humanoidRig("g1");
  const previous: LegSample = {x:13.7017946436, y:7.5094997461, z:-.0002877696, yaw:2.7143554405,
    roll:-.0082635054, pitch:-.0132583196, time:6.9577655219, blend:1, brace:0, angles:{
      "left.hip.pitch":.4573689041, "left.hip.roll":-.3548600826, "left.hip.yaw":-.4734207410,
      "left.knee":-1.0026464269, "left.ankle.pitch":.4580770687, "left.ankle.roll":-.0140490092,
      "right.hip.pitch":.2624963957, "right.hip.roll":-.2647338016, "right.hip.yaw":-.5280913429,
      "right.knee":-.6126110705, "right.ankle.pitch":.2740068771, "right.ankle.roll":-.0027598125}};
  const next = {...previous, x:13.6894899387, y:7.5146259693, z:-.0002971076, yaw:2.7793497200,
    roll:-.0088726769, pitch:-.0112112399, time:7.0394563631};
  const before = rig.pose(previous, 664);
  const angles = driveStance("g1", previous, next, 1 / 30, false);
  const after = rig.pose({...next, angles}, 665);
  expect(after.gap("left.hip.roll", 0, "base", 0)).toBeGreaterThanOrEqual(.000375 - 1e-7);
  expect(rig.sweep(before, after).fraction).toBe(1);
  const further = rig.pose({...next, angles:{...angles, "left.hip.roll":angles["left.hip.roll"]! - .03}}, 666);
  expect(further.gap("left.hip.roll", 0, "base", 0)).toBeLessThan(0);
  const stopped = rig.sweep(after, further);
  expect(stopped.fraction).toBeLessThan(1);
  expect(stopped.contacts.some(c => [c.a,c.b].some(s => s.link === "left.hip.roll") &&
    [c.a,c.b].some(s => s.link === "base"))).toBe(true);
  rig.dispose();
});

test.each([30, 32])("G1 clears its captured soup-water yield hip-cover contact and walks to the goal at %i Hz (frob-p3gch)",
  hz => replayHipYield(hz, false));
test.each([30, 32])("G1 can yield and leave a reconstructed 3.19 nm hip-cover gap at %i Hz (frob-p3gch)",
  hz => replayHipYield(hz, true));

function replayHipYield(hz: number, nearTouch: boolean) {
  // Verbatim trained-final/browser.log tick 6568 captured G1 state on soup-water yield:
  // left.hip.roll solid 0 met base solid 0 at gap +2.185 µm, 1.348 m from goal [13.751, 7.583].
  const dt = 1 / hz;
  const tick6568: LegSample = {
    x: 12.443460749935833, y: 7.25509002924583, z: -0.0006112269159691475,
    roll: -0.007609143952404196, pitch: -0.030000018166202125, yaw: 1.976944866683704,
    time: 38.42807311587916, blend: 1, brace: 0,
    angles: {
      "left.hip.pitch": 0.2951846541637424, "left.hip.roll": -0.3970254886113094, "left.hip.yaw": -0.5505054908228567,
      "left.knee": -0.5168348379534748, "left.ankle.pitch": 0.08445969755391643, "left.ankle.roll": 0.1130606063988965,
      "right.hip.pitch": -0.05398175130347847, "right.hip.roll": -0.1712606927291465, "right.hip.yaw": -0.224135631003043,
      "right.knee": -0.5094961810546839, "right.ankle.pitch": 0.5236967871826136, "right.ankle.roll": 0.11734175732405616,
    },
  };
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const g1 = fleet.robots.find(r => r.id === "g1-01")!;
  for (const r of [...fleet.robots]) if (r.id !== "g1-01") fleet.removeRobot(r.id);
  g1.pose = {t: [tick6568.x, tick6568.y, tick6568.z], q: quatFromRpy(tick6568.roll, tick6568.pitch, tick6568.yaw)};
  g1.yaw_rad = tick6568.yaw; g1.roll_rad = tick6568.roll; g1.pitch_rad = tick6568.pitch;
  g1.joints.mech_clock_s = tick6568.time; g1.joints.gait_phase = 2 * Math.PI * tick6568.time;
  g1.joints.gait_blend = 1; g1.joints.impact_brace = 0; g1.joints.leg_angles_rad = {...tick6568.angles};

  const cad = new KitchenCadFleet(), snap0 = fleet.snapshot();
  cad.sync(snap0.robots, "g1-01", null, false);
  const rig = cad.visuals.get("g1-01")!, def = articulatedRobotDef("g1-01", rig.posed.map(p => p.link));
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(def);
  const readPose = (pkt: typeof snap0, tick: number) => {
    cad.sync(pkt.robots, "g1-01", null, false);
    cad.sampleAcceptedSoles(tick);
    rig.container.updateWorldMatrix(true, true);
    const links = Object.fromEntries(rig.posed.map(p => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)]));
    const root = poseFromThreeMatrix(rig.modelRoot.matrixWorld);
    const hipGap = solidGap(
      def.links.find(l => l.id === "left.hip.roll")!.shapes[0]!, links["left.hip.roll"]!,
      def.links.find(l => l.id === "base")!.shapes[0]!, links["base"]!,
    ).gap;
    return {links, root, soles: rig.soles!.reading!, hipGap};
  };

  let initial = readPose(snap0, 0);
  expect(initial.hipGap).toBeCloseTo(2.1854776875e-6, 10);
  // Tick 6572 recorded the minimum committed gap but no second pose.
  // Reconstruct only that clearance by rolling the captured hip inward.
  const roll = "left.hip.roll", angles = {...tick6568.angles!};
  if (nearTouch) {
    const target = 3.188743369733513e-9;
    let clear = angles[roll]!, closed = clear - .015;
    const probe = structuredClone(snap0);
    for (let i = 0; i < 32; i++) {
      const mid = (clear + closed) / 2;
      probe.robots[0]!.joints.leg_angles_rad = {...angles, [roll]: mid};
      if (readPose(probe, -1).hipGap > target) clear = mid;
      else closed = mid;
    }
    angles[roll] = clear;
    g1.joints.leg_angles_rad = {...angles};
    initial = readPose(fleet.snapshot(), 0);
    expect(initial.hipGap).toBeGreaterThan(0);
    expect(initial.hipGap).toBeCloseTo(target, 11);
  }
  // Negative control: stepping left.hip.roll further inward from the captured stance stops at TOI 0 on base.
  const inwardSnap = structuredClone(snap0);
  inwardSnap.robots[0]!.joints.leg_angles_rad = {...angles, [roll]: angles[roll]! - .015};
  const inward = readPose(inwardSnap, 1);
  expect(inward.hipGap).toBeLessThan(0);
  world.setAgentPose("g1-01", initial.root, initial.links);
  const blocked = world.resolve([{
    id: "g1-01", root: {from: initial.root, to: inward.root},
    links: Object.fromEntries(Object.entries(initial.links).map(([k, f]) => [k, {from: f, to: inward.links[k]!}])),
  }]).agents.get("g1-01")!;
  expect(blocked.fraction).toBeLessThan(0.01);
  expect(blocked.contacts.some(c => [c.a.link, c.b.link].includes("left.hip.roll") && [c.a.link, c.b.link].includes("base"))).toBe(true);

  let blockedTicks = 0, minHipGap = Infinity, maxRate = 0, maxUrdfErr = 0, minFloorAfterSettle = Infinity;
  fleet.setMotionAcceptance((from, to) => {
    const a = readPose(from, 99990), b = readPose(to, 99991);
    world.setAgentPose("g1-01", a.root, a.links);
    const sw = world.resolve([{
      id: "g1-01", root: {from: a.root, to: b.root},
      links: Object.fromEntries(Object.entries(a.links).map(([k, f]) => [k, {from: f, to: b.links[k]!}])),
    }]).agents.get("g1-01")!;
    if (sw.fraction < 1) blockedTicks++;
    return new Map([["g1-01", sw.fraction]]);
  });

  // Phase 1: metered hold/yield at captured pose opens left.hip.roll/base clearance cleanly.
  fleet.setTaskPath("g1-01", [[tick6568.x, tick6568.y, 0]], "Yield to quad-arm-01");
  let pkt = fleet.snapshot(), prevAngles = angles;
  for (let i = 1; i <= 10; i++) {
    pkt = fleet.step(dt, noPrediction);
    const cur = readPose(pkt, i), ang = pkt.robots[0]!.joints.leg_angles_rad!;
    for (const j of limits) {
      const urdf = j.sign * ang[j.name]!;
      maxUrdfErr = Math.max(maxUrdfErr, j.lower - urdf, urdf - j.upper);
      maxRate = Math.max(maxRate, Math.abs(ang[j.name]! - prevAngles[j.name]!) / (dt * j.velocity));
    }
    minHipGap = Math.min(minHipGap, cur.hipGap);
    if (i >= 2) minFloorAfterSettle = Math.min(minFloorAfterSettle, cur.soles.left.floorGapM, cur.soles.right.floorGapM);
    prevAngles = {...ang};
  }
  expect(minHipGap).toBeGreaterThanOrEqual(0.000375 - 1e-7);

  // Phase 2: peer clears -> G1 walks cleanly toward the soup-water collection goal [13.751, 7.583].
  fleet.setTaskPath("g1-01", [[13.751, 7.583, 0]], "Collect soup-water");
  for (let i = 11; i <= 10 + 4 * hz; i++) {
    pkt = fleet.step(dt, noPrediction);
    const cur = readPose(pkt, i), ang = pkt.robots[0]!.joints.leg_angles_rad!;
    for (const j of limits) {
      const urdf = j.sign * ang[j.name]!;
      maxUrdfErr = Math.max(maxUrdfErr, j.lower - urdf, urdf - j.upper);
      maxRate = Math.max(maxRate, Math.abs(ang[j.name]! - prevAngles[j.name]!) / (dt * j.velocity));
    }
    minHipGap = Math.min(minHipGap, cur.hipGap);
    minFloorAfterSettle = Math.min(minFloorAfterSettle, cur.soles.left.floorGapM, cur.soles.right.floorGapM);
    prevAngles = {...ang};
  }
  const endPos = pkt.robots[0]!.pose_blender_m;
  expect(blockedTicks).toBe(0);
  expect(Math.hypot(13.751 - endPos.x, 7.583 - endPos.y)).toBeLessThan(0.25);
  expect(minHipGap).toBeGreaterThanOrEqual(0.000375 - 1e-7);
  expect(minFloorAfterSettle).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
  expect(maxUrdfErr).toBeLessThan(1e-8);
  expect(maxRate).toBeLessThanOrEqual(1.000001);
  cad.sync([], "", null, false);
}

test("G1 can step clear of the recorded knee-cap contact and still rejects a further inward motion", () => {
  const rig = humanoidRig("g1");
  const sample: LegSample = {x:13.57424801996014, y:7.089953813237413, z:-.00017085408812317864,
    yaw:.08639212490264292, roll:-.01617160906426207, pitch:-.004339981767493839, time:6.7406612792056375,
    blend:1, brace:0, angles:{
      "left.hip.pitch":.28483595026123654, "left.hip.roll":-.35537776849655023, "left.hip.yaw":-.3971114600547467,
      "left.knee":-.5389552697832243, "left.ankle.pitch":.1489078688281705, "left.ankle.roll":.11091173771916747,
      "right.hip.pitch":.5174627115759788, "right.hip.roll":.3092370924371737, "right.hip.yaw":.3004152039129439,
      "right.knee":-.8461928573325521, "right.ankle.pitch":.2779239463343817, "right.ankle.roll":-.029793249511704405,
    }};
  const start = rig.pose(sample, 6560);
  expect(Math.abs(start.gap("left.knee", 0, "right.hip.yaw", 1))).toBeLessThan(1e-7);
  expect(start.gap("left.knee", 0, "right.hip.yaw", 0)).toBeGreaterThan(.002);
  expect(start.soles.left.nearFloor).toBe(true);
  expect(start.soles.right.floorGapM).toBeGreaterThan(.03);
  const dt = 1 / 32, forward = .2, left = .3, spec = ARCHETYPE_CATALOG.g1!;
  const c = Math.cos(sample.yaw), s = Math.sin(sample.yaw);
  const next = {...sample, x: sample.x + dt * (forward * c - left * s), y: sample.y + dt * (forward * s + left * c),
    time: sample.time + dt * gaitGroundRate(spec, Math.hypot(forward, left), 0, left) / spec.nominal_speed_mps};
  const stepping = rig.pose({...next, angles: driveStance("g1", sample, next, dt, false)}, 6561);
  expect(rig.sweep(start, stepping).fraction).toBe(1);
  expect(stepping.gap("left.knee", 0, "right.hip.yaw", 1)).toBeGreaterThan(.03);
  expect(stepping.gap("left.ankle.roll", 0, "right.ankle.roll", 0)).toBeGreaterThan(.035);
  expect(stepping.soles.left.nearFloor).toBe(true);
  expect(stepping.soles.left.stanceTravelM!).toBeLessThan(.0001);
  const inward = rig.pose({...sample, angles:{...sample.angles, "left.hip.roll":sample.angles!["left.hip.roll"]!-.00025}}, 6561);
  expect(inward.gap("left.knee", 0, "right.hip.yaw", 1)).toBeLessThan(-.00005);
  const stopped = rig.sweep(start, inward);
  expect(stopped.fraction).toBeLessThan(.01);
  // The captured pose already has both OEM shoes in contact. They stop the full rig first.
  expect(start.gap("left.ankle.roll", 0, "right.ankle.roll", 0)).toBeLessThan(-.002);
  expect(stopped.contacts.some(c => c.toi === 0 && [c.a,c.b].some(s => "link" in s && s.link === "left.ankle.roll" && s.shape === 0)
    && [c.a,c.b].some(s => "link" in s && s.link === "right.ankle.roll" && s.shape === 0))).toBe(true);
  // Level the planted sole and pitch the airborne ankle. Neither change moves the knee relative to the hip.
  const clearShoes = {...sample, z:sample.z - start.soles.left.floorGapM,
    angles:{...sample.angles, "right.ankle.pitch":sample.angles!["right.ankle.pitch"]! + .1}};
  const beforeKnee = rig.pose(clearShoes, 6562);
  const afterKnee = rig.pose({...clearShoes,
    angles:{...clearShoes.angles, "left.hip.roll":sample.angles!["left.hip.roll"]! - .00025}}, 6563);
  expect(beforeKnee.soles.left.floorGapM).toBeCloseTo(0, 7);
  expect(beforeKnee.soles.right.floorGapM).toBeGreaterThan(.03);
  expect(beforeKnee.gap("left.ankle.roll", 0, "right.ankle.roll", 0)).toBeGreaterThan(.0015);
  expect(beforeKnee.gap("left.knee", 0, "right.hip.yaw", 1)).toBeCloseTo(start.gap("left.knee", 0, "right.hip.yaw", 1), 10);
  expect(afterKnee.gap("left.knee", 0, "right.hip.yaw", 1)).toBeLessThan(-.00005);
  const kneeStop = rig.sweep(beforeKnee, afterKnee);
  expect(kneeStop.fraction).toBe(0);
  expect(kneeStop.contacts.some(c => c.toi === 0 && [c.a,c.b].some(s => "link" in s && s.link === "left.knee" && s.shape === 0)
    && [c.a,c.b].some(s => "link" in s && s.link === "right.hip.yaw" && s.shape === 1))).toBe(true);
  rig.dispose();
});

test("G1's free rubber hand clears the abducted thigh in the raw kettle approach", () => {
  const rig = humanoidRig("g1");
  // Accepted no-input shift, where the full hand and thigh had a 2.48 nm gap.
  const pose = rig.pose({x: 12.003031699167856, y: 8.003720454000685, z: -.0007213459633592722,
    yaw: -.7978283365080365, roll: -.019323830068968206, pitch: -.02071585588188185, time: 6.636265825953347,
    blend: 1, brace: 0, angles: {
      "left.hip.pitch": .2741555815177566, "left.hip.roll": -.11087749449377192, "left.hip.yaw": -.1023421700928408,
      "left.knee": -.5620588424104239, "left.ankle.pitch": .27537773280807915, "left.ankle.roll": .057744728890266335,
      "right.hip.pitch": .4968335513238386, "right.hip.roll": -.3194676967770323, "right.hip.yaw": -.26484075067095714,
      "right.knee": -1.11296425188295, "right.ankle.pitch": .5488210630777515, "right.ankle.roll": .08082269470178227,
    }}, 6560);
  expect(pose.gap("right.hand", 0, "right.hip.yaw", 0)).toBeGreaterThan(.025);
  rig.dispose();
});

test("the loaded Optimus separates its real shoes during the lateral board approach", () => {
  // Mixed cold-storage run, tick 8304. The accepted pose reached the first contact between the two shoe soles.
  const sample: LegSample = {
    x: 1.4294524396083, y: 13.1676169929324, z: -.0000893426668622, yaw: 1.56794716974233,
    roll: .02245097679275, pitch: -.00422818870058, time: 69.213494185117, blend: .79404780818467, brace: 0,
    angles: {
      "left.hip.yaw": .005573463843903, "left.hip.roll": .017061046501585, "left.hip.pitch": .487665664921634,
      "left.knee": -.677125568522256, "left.ankle.pitch": .281237933175631, "left.ankle.roll": -.017086328411141,
      "right.hip.yaw": -.095043092181316, "right.hip.roll": .158123132585711, "right.hip.pitch": .225198076072357,
      "right.knee": -.499768892900704, "right.ankle.pitch": .276055294249374, "right.ankle.roll": -.157786224590677,
    },
  };
  const rig = humanoidRig("optimus"), spec = ARCHETYPE_CATALOG.optimus!;
  const from = rig.pose(sample, 8304);
  const gapBefore = from.gap("left.ankle.roll", 0, "right.ankle.roll", 0);
  expect(gapBefore).toBeCloseTo(2.10729e-9, 12);
  for (const dt of [1 / 30, 1 / 32]) {
    const speed = .25;
    const next = {...sample,
      x: sample.x + dt * speed * Math.sin(sample.yaw),
      y: sample.y - dt * speed * Math.cos(sample.yaw),
      time: sample.time + dt * gaitGroundRate(spec, speed, 0) / spec.nominal_speed_mps,
    };
    const motors = driveStance("optimus", sample, next, dt, false);
    let previous = from, previousGap = gapBefore;
    for (let step = 1; step <= 8; step++) {
      const fraction = step / 8;
      const angles = Object.fromEntries(Object.entries(sample.angles!).map(([name, old]) =>
        [name, old + fraction * (motors[name]! - old)]));
      const pose = rig.pose({...sample, angles, x: sample.x + fraction * (next.x - sample.x),
        y: sample.y + fraction * (next.y - sample.y), time: sample.time + fraction * (next.time - sample.time)}, 8304 + step);
      const gap = pose.gap("left.ankle.roll", 0, "right.ankle.roll", 0);
      expect(gap).toBeGreaterThan(previousGap);
      expect(rig.sweep(previous, pose).fraction).toBe(1);
      previous = pose;
      previousGap = gap;
    }
    expect(previousGap).toBeGreaterThan(.02);
  }
  rig.dispose();
});

test("Optimus unloads the late board sidestep without driving its grounded swing shoe through the other foot", () => {
  // Second stop of the loaded alternate-rack approach, tick 9794. Left hip roll is at its cap.
  const start: LegSample = {
    x: 1.6159311549766981, y: 13.199398758296589, z: -.00008891798130607893, yaw: 1.570792422111392,
    roll: .000008795227881108758, pitch: .00000890905529082886, time: 71.4771984535575, blend: .7938824241856557, brace: 0,
    angles: {
      "left.hip.yaw": .08308820533544861, "left.hip.roll": .14499777290933744, "left.hip.pitch": .3385033542480032,
      "left.knee": -.42908727353687764, "left.ankle.pitch": .1193295023467132, "left.ankle.roll": -.1465107776097385,
      "right.hip.yaw": -.14363425285610446, "right.hip.roll": .28245527318838765, "right.hip.pitch": .09311470751726782,
      "right.knee": -.30576860392420213, "right.ankle.pitch": .21265595768935672, "right.ankle.roll": -.28245668597899004,
    },
  };
  const rig = humanoidRig("optimus"), spec = ARCHETYPE_CATALOG.optimus!;
  const from = rig.pose(start, 9794);
  const ankles = (pose: typeof from) => pose.gap("left.ankle.roll", 0, "right.ankle.roll", 0);
  expect(ankles(from)).toBeCloseTo(2.83515239648e-9, 12);
  expect(from.soles.left.floorGapM).toBeCloseTo(-.010629315, 7);
  expect(Math.abs(from.soles.right.floorGapM)).toBeLessThan(.00001);
  // An admissible inward hip rotation must still stop on the actual pair, at the recorded contact point.
  const inward = rig.pose({...start, angles:{...start.angles, "left.hip.roll": start.angles!["left.hip.roll"]! - .004}}, 9795);
  expect(ankles(inward)).toBeLessThan(-.003);
  const stopped = rig.sweep(from, inward);
  expect(stopped.fraction).toBe(0);
  const hit = stopped.contacts.find(c => [c.a, c.b].some(s => s.link === "left.ankle.roll" && s.shape === 0) &&
    [c.a, c.b].some(s => s.link === "right.ankle.roll" && s.shape === 0))!;
  expect(hit.toi).toBe(0);
  [1.44503166794, 13.25794784801, .01566382266].forEach((v, i) => expect(hit.point[i]!).toBeCloseTo(v, 8));

  const rates: Record<string, number> = {"hip.yaw":3.2, "hip.roll":4.5, "hip.pitch":6, knee:8, "ankle.pitch":6, "ankle.roll":4.5};
  for (const hz of [30, 32]) {
    const dt = 1 / hz, speed = .25;
    let sample = start, previous = rig.pose(start, 9794), maxRate = 0;
    for (let i = 0; i < 40; i++) {
      const next = {...sample, x:sample.x + dt * speed * Math.sin(sample.yaw), y:sample.y - dt * speed * Math.cos(sample.yaw),
        time:sample.time + dt * gaitGroundRate(spec, speed, 0, -speed) / spec.nominal_speed_mps};
      const motors = driveStance("optimus", sample, next, dt, false);
      for (const [name, angle] of Object.entries(motors)) {
        const rate = rates[name.slice(name.indexOf(".") + 1)]!;
        maxRate = Math.max(maxRate, Math.abs(angle - sample.angles![name]!) / (rate * dt));
      }
      if (i === 0) {
        let last = previous;
        for (let substep = 1; substep <= 8; substep++) {
          const t = substep / 8;
          const angles = Object.fromEntries(Object.entries(motors).map(([key, v]) =>
            [key, sample.angles![key]! + t * (v - sample.angles![key]!) ]));
          const part = rig.pose({...sample, angles, x:sample.x + t * (next.x - sample.x), y:sample.y + t * (next.y - sample.y),
            time:sample.time + t * (next.time - sample.time)}, 9794 + substep);
          expect(ankles(part)).toBeGreaterThan(ankles(last));
          expect(rig.sweep(last, part).fraction).toBe(1);
          last = part;
        }
        expect(last.soles.left.floorGapM).toBeGreaterThan(0);
        expect(last.soles.right.nearFloor).toBe(true);
      }
      sample = {...next, angles:motors};
      const pose = rig.pose(sample, 9803 + i);
      expect(rig.sweep(previous, pose).fraction).toBe(1);
      for (const left of ["ankle.roll", "toe"]) for (const right of ["ankle.roll", "toe"]) {
        expect(pose.gap("left." + left, 0, "right." + right, 0)).toBeGreaterThan(0);
      }
      previous = pose;
    }
    expect(maxRate).toBeLessThanOrEqual(1.000000001);
    expect(sample.x - start.x).toBeGreaterThan(.281935);
  }
  rig.dispose();
});

function optimusKneeGap() {
  const body = optimus(false), root = new Matrix4();
  let motors: NonNullable<LegSample["angles"]> = {};
  const rig = frames({...body, links: body.links.map(link => ({...link,
    turn: link.turn && ((t: number) => motors[link.name] ?? link.turn!(t)),
  }))});
  const bearings = ["left", "right"].map(side => {
    const link = body.links.findIndex(l => l.name === side + ".knee");
    return {link, shape: bodyLinkShapes(body.links[link]!)[0]!};
  });
  return (sample: LegSample) => {
    motors = sample.angles!;
    const world = rig.pose(sample.time, root), [left, right] = bearings;
    return solidGap(left!.shape, poseFromThreeMatrix(world[left!.link]!), right!.shape, poseFromThreeMatrix(world[right!.link]!)).gap;
  };
}

// Recorded encoder states before pickup and while carrying the hotel. At the final empty
// contact the requested end pose was clear, but the intervening turn crossed the other knee.
for (const capture of [
  {tick:44518, load:"empty", slip:false, inwardPitch:.4356242160319397, previous:{
    x:9.96257329294324,y:9.1765597330479,z:-.000150924426818847,roll:-.00417668383524598,pitch:.00625923783928027,yaw:2.68454393573339,time:141.50671348703847,
    angles:{"left.hip.yaw":-.8326430600155577,"left.hip.roll":.07967491225832127,"left.hip.pitch":.3351853927593486,
      "left.knee":-.6472608462206514,"left.ankle.pitch":.2837253420048358,"left.ankle.roll":-.08568512047550851,
      "right.hip.yaw":-.06496699388719526,"right.hip.roll":-.05406618672087173,"right.hip.pitch":.3520975907912822,
      "right.knee":-.6080289594165763,"right.ankle.pitch":.2556755646828366,"right.ankle.roll":.05365102200472788}},
    next:{x:9.95710739507173,y:9.17903055386017,z:-.000143483288018767,roll:-.0040913119437853,pitch:.00423172579789222,yaw:2.74953821528553,time:141.59137755056562}},
  {tick:44523, load:"empty", slip:false, inwardPitch:.6309200253302705, previous:{
    x:9.9573637296831,y:9.17891466230086,z:-.000143832802408439,roll:-.00409531767197535,pitch:.00432674319477755,yaw:2.74649006102587,time:141.58740763058344,
    angles:{"left.hip.yaw":-.8968379542084703,"left.hip.roll":.08796999360704852,"left.hip.pitch":.4309200253304524,
      "left.knee":-.8248122349702713,"left.ankle.pitch":.2674732841881503,"left.ankle.roll":-.09258000791070728,
      "right.hip.yaw":-.1268921742683618,"right.hip.roll":-.04795282703682009,"right.hip.pitch":.2998442275592401,
      "right.knee":-.5328031333819624,"right.ankle.pitch":.2324763409198219,"right.ankle.roll":.04737780728223136}},
    next:{x:9.9525828693651,y:9.18075762067276,z:-.000147382899029138,roll:-.00405810820327016,pitch:.00132106676391722,yaw:2.80126363782229,time:141.6720716941106},
    crossing:{"left.hip.yaw":-.8968379542084703,"left.hip.roll":.09197036296519437,"left.hip.pitch":.6309200253302705,
      "left.knee":-1.08084349254714,"left.ankle.pitch":.2822870104130434,"left.ankle.roll":-.09658037726885313,
      "right.hip.yaw":-.1268921742683618,"right.hip.roll":-.04494497854013195,"right.hip.pitch":.2251166887695429,
      "right.knee":-.5085284176421236,"right.ankle.pitch":.2829291639696804,"right.ankle.roll":.04436995878554321}},
  {tick:19216, slip:false, inwardPitch:.363346216198, previous:{
    x:12.759405433965, y:9.07110182699, z:-.000734481213, yaw:2.842947986252, roll:-.011545876025, pitch:-.020098206138, time:135.010837146456,
    angles:{"left.hip.yaw":-.89814000436082, "left.hip.roll":-.20052048728045, "left.hip.pitch":.1991365299895,
      "left.knee":-.71613261715683, "left.ankle.pitch":.37936478678076, "left.ankle.roll":.19930551863055,
      "right.hip.yaw":-.068032689739204, "right.hip.roll":-.053473948783961, "right.hip.pitch":.32051418645518,
      "right.knee":-.48739282615583, "right.ankle.pitch":.16620627352163, "right.ankle.roll":.053601991314021}},
    next:{x:12.733828305806, y:9.074821670342, z:-.000796405916, yaw:2.850971376062, roll:-.011682745323, pitch:-.027465424619, time:135.053914341213}},
  {tick:19221, slip:true, inwardPitch:.411528565932, previous:{
    x:12.734667081482, y:9.074699537449, z:-.000794354593, yaw:2.850712822747, roll:-.011678376106, pitch:-.027224329891, time:135.052503986926,
    angles:{"left.hip.yaw":-.79498888458392, "left.hip.roll":-.055464018617854, "left.hip.pitch":.35797238565242,
      "left.knee":-.9164430926011, "left.ankle.pitch":.52021306198043, "left.ankle.roll":.054249049967945,
      "right.hip.yaw":-.075668444723072, "right.hip.roll":-.058193326715064, "right.hip.pitch":.31143654768307,
      "right.knee":-.51385923201842, "right.ankle.pitch":.2014650984786, "right.ankle.roll":.060181730593793}},
    next:{x:12.728781277411, y:9.075353187287, z:-.000779796342, yaw:2.858953910899, roll:-.011876932212, pitch:-.029627918806, time:135.065664105557}},
]) test(`the ${capture.load ?? "loaded"} Optimus clears its supporting knee in the pasta aisle at encoder tick ${capture.tick}`, () => {
  const rig = humanoidRig("optimus"), dt = 1 / 30;
  const previous = {...capture.previous, blend:1, brace:0}, next = {...capture.next, blend:1, brace:0};
  const before = rig.pose(previous, capture.tick - 1);
  expect(before.soles.left.floorGapM).toBeGreaterThan(.002);
  expect(before.soles.right.nearFloor).toBe(true);
  const angles = driveStance("optimus", previous, next, dt, capture.slip);
  // Restore the real inward hip command. The same two rigid bearings must still stop it.
  const inward = rig.pose({...next,angles:capture.crossing ?? {...angles,"left.hip.pitch":capture.inwardPitch}}, capture.tick);
  const refused = rig.sweep(before, inward);
  const inwardGap = inward.gap("left.knee",0,"right.knee",0);
  if (capture.crossing) expect(inwardGap).toBeGreaterThan(.010);
  else expect(inwardGap).toBeLessThan(-.001);
  expect(refused.fraction).toBeLessThan(.98);
  expect(refused.contacts.some(c => [c.a, c.b].every(hit => hit.link?.endsWith(".knee") && hit.shape === 0))).toBe(true);
  const cleared = rig.pose({...next,angles}, capture.tick+1);
  expect(cleared.gap("left.knee",0,"right.knee",0)).toBeGreaterThanOrEqual(.00149);
  expect(rig.sweep(before, cleared).fraction).toBe(1);
  expect(cleared.soles.left.floorGapM).toBeGreaterThan(.02);
  if (!capture.crossing) expect(cleared.links["right.ankle.roll"]).toEqual(inward.links["right.ankle.roll"]);
  expect(Math.abs(angles["left.hip.pitch"]!-previous.angles["left.hip.pitch"])).toBeLessThanOrEqual(6*dt+1e-9);
  rig.dispose();
});

// Mixed shift, factor seed 6, ticks 21967 to 21972: Optimus turns out of the aisle with empty hands at 0.72 m/s while its
// path adds a 0.13 m/s sidestep. Both end poses clear by centimetres; the motion between them does not.
const aisleTurn = {
  approach: {x: 12.39510003173, y: 12.99672964635, z: -0.0005580534765759, yaw: -3.026779252934, roll: 0.01460912747314, pitch: -0.005971680410561, time: 163.100183205,
    angles: {
      "left.hip.yaw": 0.1477801541924, "left.hip.roll": 0.05297057310955, "left.hip.pitch": 0.2577034232158,
      "left.knee": -0.510824457355, "left.ankle.pitch": 0.2511730913109, "left.ankle.roll": -0.05383060710556,
      "right.hip.yaw": 0.7933276280363, "right.hip.roll": 0.08311597855822, "right.hip.pitch": 0.3216885559601,
      "right.knee": -0.9248596086734, "right.ankle.pitch": 0.5103263754846, "right.ankle.roll": -0.01410541599861}},
  next: {x: 12.36656617, y: 12.99833798, z: -0.0005927176744, yaw: -3.057826638, roll: 0.01593546265, pitch: -0.007409474483, time: 163.1894953},
  held: {x: 12.39313414715, y: 12.99684047045, z: -0.0005604405405004, yaw: -3.028921655228, roll: 0.01470048765065, pitch: -0.006071106790115, time: 163.106341612,
    angles: {
      "left.hip.yaw": 0.1477801541924, "left.hip.roll": 0.05303553258814, "left.hip.pitch": 0.2539892396215,
      "left.knee": -0.5124334531525, "left.ankle.pitch": 0.2564962707028, "left.ankle.roll": -0.05389556658414,
      "right.hip.yaw": 0.7933276280363, "right.hip.roll": 0.08031852707824, "right.hip.pitch": 0.3232991231064,
      "right.knee": -0.9243124619174, "right.ankle.pitch": 0.5016889690449, "right.ankle.roll": -0.01441846142554}},
};
for (const [when, side] of [["as it comes up to the other knee", "approach"], ["from the knee contact it stopped at", "held"]] as const) {
  test(`the empty Optimus swings its knee past the supporting one ${when} in the aisle turn`, () => {
    const rig = humanoidRig("optimus"), dt = 1 / 30, spec = ARCHETYPE_CATALOG.optimus!;
    const previous: LegSample = {...aisleTurn[side], blend:1, brace:0};
    // From rest the controller asks for a slow start along the same turn.
    const yaw = previous.yaw - .25 * dt;
    const next: LegSample = side === "approach" ? {...aisleTurn.next, blend:1, brace:0} : {...previous,
      x:previous.x + dt * .1 * Math.cos(yaw), y:previous.y + dt * .1 * Math.sin(yaw), yaw:previous.yaw - .5 * dt,
      time:previous.time + dt * gaitGroundRate(spec, .1, -.5) / spec.nominal_speed_mps};
    const before = rig.pose(previous, 1), angles = driveStance("optimus", previous, next, dt, false);
    const after = rig.pose({...next, angles}, 2);
    expect(rig.sweep(before, after).fraction).toBe(1);
    expect(after.gap("left.knee",0,"right.knee",0)).toBeGreaterThan(.0015);
    expect(after.soles.left.nearFloor).toBe(true);
    expect(after.soles.right.floorGapM).toBeGreaterThan(.02);
    const swing = "right.hip.pitch", moved = angles[swing]! - previous.angles![swing]!;
    expect(Math.abs(moved)).toBeLessThanOrEqual(6 * dt + 1e-9);
    // The untrimmed pitch ends just as clear and still strikes the other knee on the way.
    const through = rig.pose({...next, angles:{...angles, [swing]:previous.angles![swing]! + (side === "approach" ? 6 * dt : .1)}}, 3);
    expect(through.gap("left.knee",0,"right.knee",0)).toBeGreaterThan(.02);
    const refused = rig.sweep(before, through);
    expect(refused.fraction).toBeLessThan(.05);
    expect(refused.contacts.some(c => [c.a, c.b].every(hit => hit.link?.endsWith(".knee")))).toBe(true);
    rig.dispose();
  });
}

// Morris t0-p6 and p7. The right swing crosses into double support on the
// slippery pasta approach while both soles are still clear of the floor.
for (const sample of [
  {
    when: "before contact",
    link: "right.ankle.roll",
    previous: {
      x: 9.946946618018833, y: 8.11688315602944, z: -.0012305571151679335, yaw: 1.3773516614253247,
      roll: -.020376517157892467, pitch: -.023258229455596892, time: 180.84379744624323,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .041832107515034564, "left.hip.pitch": -.06975528784415197,
        "left.knee": -.6554129612653294, "left.ankle.pitch": .7885103549883319, "left.ankle.roll": -.04260312746902313,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.145, "right.hip.pitch": .28565396238046814,
        "right.knee": -1.364252148138956, "right.ankle.pitch": .614518882650765, "right.ankle.roll": .09467306829993727,
      },
    },
    next: {x: 9.941315045007407, y: 8.145028395574789, z: -.001145881933994338, yaw: 1.417895466685766,
      roll: -.02097938123287161, pitch: -.022495291704609205, time: 181.02000221328015},
    blocked: {"left.hip.pitch": -.19971552910281234, "right.hip.pitch": .16358172055630582},
  },
  {
    when: "from the stopped pose",
    link: "right.ankle.roll",
    previous: {
      x: 9.943860391538339, y: 8.13230700714802, z: -.001184152090158032, yaw: 1.399573936019296,
      roll: -.02070696408312145, pitch: -.022840373394085844, time: 180.94036610763038,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .05317112304969769, "left.hip.pitch": -.1409830954143613,
        "left.knee": -.6571948547778677, "left.ankle.pitch": .8615200560710794, "left.ankle.roll": -.05394214300368626,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.13790647806366108, "right.hip.pitch": .21876034684886933,
        "right.knee": -1.2855966311201488, "right.ankle.pitch": .5428776512731089, "right.ankle.roll": .0836142926488803,
      },
    },
    next: {x: 9.942178611229348, y: 8.137482792028724, z: -.0011485756518313333, yaw: 1.4417535693538945,
      roll: -.021458336899977785, pitch: -.024847447647718568, time: 181.0335898228829},
    blocked: {"left.hip.pitch": -.2397353258753317, "right.hip.pitch": .22395338122003264},
  },
  {
    // The heel cleared the first step. The pitch bearing then caught the
    // shin midway through the next step despite the positive endpoint gap.
    when: "through the following ankle rotation",
    link: "right.ankle.pitch",
    previous: {
      x: 9.941315045007407, y: 8.145028395574789, z: -.001145881933994338, yaw: 1.417895466685766,
      roll: -.02097938123287161, pitch: -.022495291704609205, time: 181.02000221328015,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .0625216246552587, "left.hip.pitch": -.19971552910281234,
        "left.knee": -.6586769038632426, "left.ankle.pitch": .9217345388449054, "left.ankle.roll": -.06329264460924727,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.13205789895027673, "right.hip.pitch": .21138931895205293,
        "right.knee": -1.2206882126391874, "right.ankle.pitch": .4837575914155131, "right.ankle.roll": .07449495234257092,
      },
    },
    next: {x: 9.934720395552908, y: 8.174358321656637, z: -.0010738495446279686, yaw: 1.4541192251690396,
      roll: -.021026374743066328, pitch: -.0217660094333587, time: 181.19153127675185},
    blocked: {
      "left.hip.yaw": .051809741425488554, "left.hip.roll": .13823189753130605, "left.hip.pitch": -.12060015529823898,
      "left.knee": -.7674449951137581, "left.ankle.pitch": .9169690378299403, "left.ankle.roll": -.08146642996994471,
      "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.11367262025887429, "right.hip.pitch": .07851000016875065,
      "right.knee": -1.2110428441042957, "right.ankle.pitch": .6069915416639239, "right.ankle.roll": .05610967365116848,
    },
  },
  {
    when: "from contact with the ankle bearing",
    link: "right.ankle.pitch",
    previous: {
      x: 9.937955427853264, y: 8.159970382294615, z: -.0011091852199174074, yaw: 1.4363497625264152,
      roll: -.021003327837505026, pitch: -.02212378186272801, time: 181.1073873504391,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .1010918096559343, "left.hip.pitch": -.15940938261166274,
        "left.knee": -.7140904629592488, "left.ankle.pitch": .9193069390116827, "left.ankle.roll": -.07255123850215962,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.12269157116434565, "right.hip.pitch": .1436940646082046,
        "right.knee": -1.2157741023745219, "right.ankle.pitch": .5465387354946959, "right.ankle.roll": .06512862455663984,
      },
    },
    next: {x: 9.936183075760436, y: 8.165140910845427, z: -.001077579055150481, yaw: 1.4743948799162507,
      roll: -.02168890517755407, pitch: -.024191259784167606, time: 181.19399066987245},
    blocked: {"left.hip.pitch": -.043185337279590764, "right.hip.pitch": .059416835180099326},
  },
  {
    when: "as the heel crosses the other ankle",
    lower: "left.ankle.pitch", link: "right.ankle.roll",
    previous: {
      x: 9.934720395552908, y: 8.174358321656637, z: -.0010738495446279686, yaw: 1.4541192251690396,
      roll: -.021026374743066328, pitch: -.0217660094333587, time: 181.19153127675185,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .13823189753130605, "left.hip.pitch": -.12060015529823898,
        "left.knee": -.7674449951137581, "left.ankle.pitch": .9169690378299403, "left.ankle.roll": -.08146642996994471,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.11367262025887429, "right.hip.pitch": .08826232396122488,
        "right.knee": -1.2110428441042957, "right.ankle.pitch": .6069915416639239, "right.ankle.roll": .05610967365116848,
      },
    },
    next: {x: 9.932693334999135, y: 8.20211659200421, z: -.0010306089617053656, yaw: 1.46916511415517,
      roll: -.017265406397134853, pitch: -.019841506017399292, time: 181.25984151343184},
    blocked: {"left.hip.pitch": .07939984470157913, "right.hip.pitch": .026663367211677808},
  },
  {
    when: "from ankle-to-heel contact at the hip roll stop",
    lower: "left.ankle.pitch", link: "right.ankle.roll",
    previous: {
      x: 9.934524368037344, y: 8.177041115698389, z: -.0010695495096092944, yaw: 1.455653648530589,
      roll: -.02066725798671243, pitch: -.021598765557014232, time: 181.19827947159948,
      angles: {
        "left.hip.yaw": .051809741425488554, "left.hip.roll": .13857793218287848, "left.hip.pitch": -.10062232517555458,
        "left.knee": -.7894165468177231, "left.ankle.pitch": .9188559035948567, "left.ankle.roll": -.08181246462151719,
        "right.hip.yaw": -.7598680144862967, "right.hip.roll": -.11341191067044659, "right.hip.pitch": .08216866337208709,
        "right.knee": -1.208840695272089, "right.ankle.pitch": .6108830534208546, "right.ankle.roll": .05584896406274077,
      },
    },
    next: {x: 9.934075700469162, y: 8.18292699225743, z: -.0010411567814049621, yaw: 1.4716030431477127,
      roll: -.02056575413291033, pitch: -.024173965237449812, time: 181.23599643849712},
    blocked: {"left.knee": -.9253305083703675, "right.knee": -1.1940852493085718},
  },
]) test(`Optimus clears the opposite leg with its slipping shoe ${sample.when}`, () => {
  const rig = humanoidRig("optimus"), dt = 1 / 30;
  const previous = {...sample.previous, blend: 1, brace: 0}, next = {...sample.next, blend: 1, brace: 0};
  const before = rig.pose(previous, 0);
  const angles = driveStance("optimus", previous, next, dt, true);
  const crossedAngles = {...angles};
  Object.assign(crossedAngles, sample.blocked);
  const crossed = rig.pose({...next, angles: crossedAngles}, 1);
  const hit = rig.sweep(before, crossed);
  const lower = sample.lower ?? "left.knee";
  expect(hit.fraction).toBeLessThan(.56);
  expect(hit.contacts.some(({a, b}) =>
    (a.link === lower && b.link === sample.link) || (b.link === lower && a.link === sample.link))).toBe(true);
  const clear = rig.pose({...next, angles}, 2);
  expect(rig.sweep(before, clear).fraction).toBe(1);
  expect(clear.gap(lower, lower === "left.knee" ? 3 : 0, sample.link, 0)).toBeGreaterThanOrEqual(.00149);
  for (const side of ["left", "right"] as const) {
    const hip = `${side}.hip.pitch` as const;
    expect(Math.abs(angles[hip]! - previous.angles[hip])).toBeLessThanOrEqual(6 * dt + 1e-9);
    const knee = `${side}.knee` as const;
    expect(Math.abs(angles[knee]! - previous.angles[knee])).toBeLessThanOrEqual(8 * dt + 1e-9);
    expect(clear.soles[side].floorGapM).toBeGreaterThan(0);
  }
  rig.dispose();
});

test("Optimus clears the opposing knee on the slipping approach to collect the pasta pan", () => {
  // Seed 1 at 32 Hz. The unloaded turn reached both sagittal motor limits.
  const dt = 1 / 32, rig = humanoidRig("optimus");
  const previous = {x: 9.962610648186564, y: 8.683942719015471, z: -.006107213643096301,
    yaw: .8826929194037625, roll: -.007319394143289415, pitch: -.01230795344207003, time: 350.47451035195326,
    blend: 1, brace: 0, angles: {
      "left.hip.yaw": -.7785085897557558, "left.hip.roll": .05836535345608205, "left.hip.pitch": .40702733469627145,
      "left.knee": -.7048833727822205, "left.ankle.pitch": .26624637532141815, "left.ankle.roll": -.05188851704704154,
      "right.hip.yaw": -.06461458692393698, "right.hip.roll": -.028609625218053027, "right.hip.pitch": .39340438350915624,
      "right.knee": -.6882030897404466, "right.ankle.pitch": .2974833257368194, "right.ankle.roll": .028801677117231105,
    }};
  const next = {x: 9.96049954431515, y: 8.68820917534135, z: -.0058426147222961035,
    yaw: .9414264192105414, roll: -.00969221428997863, pitch: -.013140086654590754, time: 350.643113977753, blend: 1, brace: 0};
  const rejected = {...previous.angles,
    "left.hip.roll": .07381403456171837, "left.hip.pitch": .5945273346962714, "left.knee": -.9548833727822205,
    "left.ankle.pitch": .2915182739506057, "left.ankle.roll": -.06733719815267786,
    "right.hip.roll": -.015081197428094259, "right.hip.pitch": .23793980081675847, "right.knee": -.6295923804002943,
    "right.ankle.pitch": .3943371990890649, "right.ankle.roll": .015273249327272337};
  const before = rig.pose(previous, 0), inward = rig.pose({...next, angles: rejected}, 1);
  const stop = rig.sweep(before, inward);
  expect(stop.fraction).toBeLessThan(.001);
  expect(stop.contacts.some(c => c.a.link === "left.knee" && c.b.link === "right.knee")).toBe(true);
  const angles = driveStance("optimus", previous, next, dt, true);
  const clear = rig.pose({...next, angles}, 2);
  expect(before.soles.left.floorGapM).toBeLessThan(-.003);
  expect(before.soles.right.floorGapM).toBeLessThan(-.0009);
  expect(rig.sweep(before, clear).fraction).toBe(1);
  expect(clear.gap("left.knee", 0, "right.knee", 0)).toBeGreaterThan(.00149);
  for (const side of ["left", "right"] as const) {
    expect(clear.soles[side].floorGapM).toBeGreaterThan(.003);
    for (const [name, speed] of [["hip.roll", 4.5], ["hip.pitch", 6], ["knee", 8], ["ankle.pitch", 6]] as const) {
      const key = `${side}.${name}` as const;
      expect(Math.abs(angles[key]! - previous.angles[key])).toBeLessThanOrEqual(speed * dt + 1e-9);
    }
  }
  for (let i = 1; i < 16; i++) {
    const u = i / 16, partial = {...next, angles: Object.fromEntries(Object.entries(previous.angles)
      .map(([name, start]) => [name, start + (angles[name]! - start) * u]))};
    for (const key of ["x", "y", "z", "yaw", "roll", "pitch", "time"] as const) {
      partial[key] = previous[key] + (next[key] - previous[key]) * u;
    }
    const step = rig.pose(partial, 2 + i);
    for (const side of ["left", "right"] as const) {
      expect(step.soles[side].floorGapM).toBeGreaterThan(before.soles[side].floorGapM);
    }
  }
  rig.dispose();
});

test("the Optimus knee bearings clear each other through left and right aisle turns", () => {
  const spec = ARCHETYPE_CATALOG.optimus!, gap = optimusKneeGap();
  const approaches = [
    {phase: 0.23, approach: 0.8, forward: 0.33, lateral: 0, lead: 14, ramp: 5},
    {phase: 0, approach: 0.61, forward: 0.1, lateral: 0.16, lead: 15, ramp: 7},
    {phase: 0.55, approach: 0.61, forward: 0.1, lateral: -0.16, lead: 15, ramp: 7},
  ];
  for (const path of approaches) for (const direction of [-1, 1]) {
    const dt = 1 / 30;
    let previous: LegSample = {x: 0, y: 0, z: 0, yaw: 0, roll: 0, pitch: 0, time: path.phase, blend: 1, brace: 0};
    let clearance = Infinity;
    for (let i = 0; i < 70; ++i) {
      const engage = Math.max(0, Math.min(1, (i - path.lead) / path.ramp));
      const speed = path.lateral ? path.approach + (path.forward - path.approach) * engage :
        i < path.lead ? path.approach : path.forward;
      const side = direction * path.lateral * engage, yawRate = direction * 1.5 * engage;
      const heading = previous.yaw + dt * yawRate / 2;
      const next = {...previous, x: previous.x + dt * (speed * Math.cos(heading) - side * Math.sin(heading)),
        y: previous.y + dt * (speed * Math.sin(heading) + side * Math.cos(heading)), yaw: previous.yaw + dt * yawRate,
        time: previous.time + dt * gaitGroundRate(spec, Math.hypot(speed, side), yawRate) / spec.nominal_speed_mps};
      previous = {...next, angles: driveStance("optimus", previous, next, dt, false)};
      clearance = Math.min(clearance, gap(previous));
    }
    expect(clearance).toBeGreaterThan(0.001);
  }
});

test("the loaded Optimus can step away from its real bilateral knee contact", () => {
  // Browser tick 417, carrying produce out of the walk-in. The measured gap was 11.6793 micrometres.
  const sample = {x: 5.76064497636, y: 2.93179977587, z: -0.00009158969, yaw: 2.49077525946,
    roll: 0.00237360748, pitch: -0.02827650899, time: 4.32126907940, blend: 1, brace: 0,
    angles: {
      "left.hip.yaw": -0.21307542747, "left.hip.roll": 0.03502441325, "left.hip.pitch": 0.46231608784,
      "left.knee": -0.76047846441, "left.ankle.pitch": 0.40271996440, "left.ankle.roll": -0.03926641352,
      "right.hip.yaw": 0.29997696591, "right.hip.roll": 0.00392559378, "right.hip.pitch": 0.45168277568,
      "right.knee": -0.56783618332, "right.ankle.pitch": 0.11419055209, "right.ankle.roll": -0.01212950559,
    }};
  const gap = optimusKneeGap(), initialGap = gap(sample), dt = 1 / 30, spec = ARCHETYPE_CATALOG.optimus!;
  expect(initialGap).toBeCloseTo(0.0000116793, 9);
  for (const yawRate of [-0.6, -1, -1.5]) for (const forward of [0, 0.1, 0.3]) {
    const heading = sample.yaw + yawRate * dt / 2;
    const next = {...sample, x: sample.x + dt * forward * Math.cos(heading), y: sample.y + dt * forward * Math.sin(heading),
      yaw: sample.yaw + yawRate * dt, time: sample.time + dt * gaitGroundRate(spec, forward, yawRate) / spec.nominal_speed_mps};
    const solved = driveStance("optimus", sample, next, dt, false);
    let previousGap = initialGap;
    for (const f of [0.25, 0.5, 0.75, 1]) {
      const angles = Object.fromEntries(Object.entries(sample.angles).map(([name, old]) => [name, old + (solved[name]! - old) * f]));
      const distance = gap({...sample, time: sample.time + (next.time - sample.time) * f, angles});
      expect(distance).toBeGreaterThan(previousGap);
      previousGap = distance;
    }
    expect(previousGap).toBeGreaterThan(0.02);
  }
});

test("the Optimus hip-roll caps stay clear of the yaw motors during sideways steps in either direction", () => {
  const body = optimus(false), spec = ARCHETYPE_CATALOG.optimus!, root = new Matrix4();
  let motors: NonNullable<LegSample["angles"]> = {};
  const rig = frames({...body, links: body.links.map(link => ({...link,
    turn: link.turn && ((t: number) => motors[link.name] ?? link.turn!(t)),
  }))});
  const hips = ["left", "right"].map(side => {
    const roll = body.links.findIndex(l => l.name === side + ".hip.roll");
    const yaw = body.links.findIndex(l => l.name === side + ".hip.yaw");
    return {roll, yaw, cap: bodyLinkShapes(body.links[roll]!)[1]!, housing: bodyLinkShapes(body.links[yaw]!)[0]!};
  });
  const speed = 0.24, dt = 1/30;
  for (const direction of [-1, 1]) {
    let sample: LegSample = {x: 0, y: 0, z: 0, roll: 0, pitch: 0, yaw: 0, time: 0, blend: 1, brace: 0};
    const smallest = [Infinity, Infinity];
    for (let i = 0; i < 75; ++i) {
      const next = {...sample, y: sample.y + direction * speed * dt,
        time: sample.time + dt * speed / spec.nominal_speed_mps};
      motors = driveStance("optimus", sample, next, dt, false);
      sample = {...next, angles: motors};
      const world = rig.pose(sample.time, root);
      hips.forEach(({roll, yaw, cap, housing}, j) => {
        const gap = solidGap(cap, poseFromThreeMatrix(world[roll]!), housing, poseFromThreeMatrix(world[yaw]!)).gap;
        smallest[j] = Math.min(smallest[j]!, gap);
      });
    }
    for (const gap of smallest) {
      expect(gap).toBeGreaterThan(0.001);
      expect(gap).toBeLessThan(0.002);
    }
  }
});

for (const side of ["right", "left"] as const) test("the loaded Optimus clears its " + side + " free hand during a turning step", () => {
  // The trained board delivery at tick 5364 swung its right thigh into the little finger.
  // Reflect the same leg motors and gait phase for a tray carried in the other hand.
  const sign = side === "right" ? 1 : -1, other = side === "right" ? "left" : "right";
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "service");
  const robot = fleet.snapshot().robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
  Object.assign(robot.joints, {mech_clock_s: 58.75160063265 + (sign < 0 ? OPTIMUS_GAIT.period / 2 : 0),
    gait_phase: 369.14719386834 + (sign < 0 ? Math.PI : 0), gait_blend: 1, impact_brace: .28,
    waist_yaw_rad: sign * .1223003873});
  const cad = new KitchenCadFleet();
  cad.sync([robot], id, null, false);
  const rig = cad.visuals.get(id)!;
  const link = (name: string) => rig.posed.find(p => p.link.name === name)!;
  const thigh = link(side + ".hip.pitch"), finger = link(side + ".hand.little.pip");
  const waist = link("waist.pitch"), shoulder = link(side + ".shoulder.roll");
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(articulatedRobotDef(id, rig.posed.map(p => p.link)));
  function surface(node: typeof thigh, index: number) {
    const part = node.link.parts.find(part => bodyLinkShapeIndices(node.link, p => p === part).includes(index))!;
    const vertices = solid(part.s, part.d).getAttribute("position"), local = ownPlace(part);
    const shape = bodyLinkShapes(node.link)[index]!;
    return {shape, minProjection(axis: Vector3) {
      const position = new Vector3(), transform = new Matrix4().multiplyMatrices(node.node.matrixWorld, local);
      let min = Infinity;
      for (let i = 0; i < vertices.count; i++) min = Math.min(min, position.fromBufferAttribute(vertices, i).applyMatrix4(transform).dot(axis));
      return min;
    }};
  }
  const shell = surface(thigh, 1), pad = surface(finger, 2);
  function pose(t: number, inward = 0) {
    const legs: Record<string, number> = {};
    for (const [name, yaw, roll, pitch, knee, anklePitch, ankleRoll] of [
      [side, -.486088, -.113761, .766818, -.798921, .097579, .113648],
      [other, .033862, .050153, .141185, -.631076, .489923, -.050152],
    ] as const) {
      legs[name + ".hip.yaw"] = sign * t * yaw;
      legs[name + ".hip.roll"] = sign * t * roll;
      legs[name + ".hip.pitch"] = pitch;
      legs[name + ".knee"] = knee;
      legs[name + ".ankle.pitch"] = anklePitch;
      legs[name + ".ankle.roll"] = sign * t * ankleRoll;
    }
    robot.joints.leg_angles_rad = legs;
    cad.sync([robot], id, null, false);
    // Keep a working lean within the waist motor range. Only the negative control
    // asks the free shoulder to roll back into the path of the advancing thigh.
    waist.node.quaternion.copy(waist.set).multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), -.22));
    shoulder.node.quaternion.multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), sign * inward));
    rig.container.updateWorldMatrix(true, true);
    const frames = Object.fromEntries(rig.posed.map(p => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)]));
    const gap = solidGap(shell.shape, frames[thigh.link.name]!, pad.shape, frames[finger.link.name]!);
    const normal = new Vector3(gap.n[0], gap.n[2], -gap.n[1]);
    return {frames, root: poseFromThreeMatrix(rig.modelRoot.matrixWorld), gap: gap.gap,
      triangleGap: shell.minProjection(normal) + pad.minProjection(normal.negate())};
  }
  function sweep(from: ReturnType<typeof pose>, to: ReturnType<typeof pose>) {
    world.setAgentPose(id, from.root, from.frames);
    const links = Object.fromEntries(Object.entries(from.frames).map(([name, p]) => [name, {from: p, to: to.frames[name]!}]));
    return world.resolve([{id, root: {from: from.root, to: to.root}, links}]).agents.get(id)!;
  }
  let previous = pose(0), minimumGap = previous.gap, minimumTriangleGap = previous.triangleGap;
  for (let i = 1; i <= 32; i++) {
    const next = pose(i / 32);
    expect(sweep(previous, next).fraction).toBe(1);
    minimumGap = Math.min(minimumGap, next.gap);
    minimumTriangleGap = Math.min(minimumTriangleGap, next.triangleGap);
    previous = next;
  }
  expect(minimumGap).toBeGreaterThan(.025);
  expect(minimumTriangleGap).toBeGreaterThan(.025);
  expect(pose(1, .18).gap).toBeLessThan(-.015);
  let arrest = false;
  for (let i = 1; i <= 18; i++) {
    const step = pose(1, i * .01), move = sweep(previous, step);
    if (move.fraction < 1) {
      expect(i).toBeGreaterThan(1);
      expect(move.contacts.some(c => [c.a.link, c.b.link].includes(thigh.link.name) &&
        [c.a.link, c.b.link].some(l => l?.startsWith(side + ".hand.")))).toBe(true);
      expect(sweep(previous, pose(1, (i - 2) * .01)).fraction).toBe(1);
      arrest = true;
      break;
    }
    previous = step;
  }
  expect(arrest).toBe(true);
}, 30000);

function maneuver(kind: "optimus" | "g1", wet: boolean, hz: number) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const id = kind + "-01";
  for (const other of [...fleet.robots]) if (other.id !== id) fleet.removeRobot(other.id);
  const robot = fleet.robots[0]!;
  // The service map's actual spill covers this point. Point both robots across
  // the aisle so the maneuver requires a substantial, measured change of heading.
  robot.pose.t = [7.15, 8.2, 0];
  fleet.toggleHazard("wet_floor", wet);
  const dir = robot.yaw_rad + 1.2;
  fleet.setTaskPath(id, [[7.15 + 2.5 * Math.cos(dir), 8.2 + 2.5 * Math.sin(dir), 0]], "Cross aisle");
  const cad = new KitchenCadFleet(), straight = new KitchenCadFleet();
  const read = (source: KitchenCadFleet, r: RobotPacket, t: number) => {
    source.sync([r], id, null, false);
    source.sampleAcceptedSoles(t);
    return source.visuals.get(id)!.soles!.reading!;
  };
  const start = fleet.snapshot().robots[0]!;
  let previous = read(cad, start, 0), oldStraight = read(straight, start, 0);
  let lowestSole = Math.min(previous.left.floorGapM, previous.right.floorGapM);
  let old = start, dry = 0, nominal = 0, drySamples = 0, nominalSamples = 0;
  let saturated = 0, slipping = 0, swing = 0, maxLoss = 0, maxYawSpeed = 0, pinError = 0, limitError = 0, worstRate = 0;
  let openLoopChecks = 0, excessYaw = 0;
  const dt = 1 / hz;
  for (let i = 1; i <= 2 * hz; i++) {
    const packet = fleet.step(dt, noPrediction), r = packet.robots[0]!;
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const c = r.mechanics.contact, angles = r.joints.leg_angles_rad!;
    expect(c.step_peak_slip_ratio!).toBeGreaterThanOrEqual(c.slip_ratio);
    expect(Object.keys(angles).length).toBe(12);
    const soles = read(cad, r, i);
    lowestSole = Math.min(lowestSole, soles.left.floorGapM, soles.right.floorGapM);
    // Same accepted chassis, phase, bend and bumper response. Remove only the
    // new commands to measure what the unsteered CAD gait would have done.
    const unsteered = read(straight, {...r, joints: {...r.joints, leg_angles_rad: undefined}}, i);
    const current = travel(previous, soles), original = travel(oldStraight, unsteered);
    if (c.step_peak_slip_ratio! < 1e-6 && Math.abs(r.velocity.angular_rps[2]) > 0.3) {
      dry += current.length; drySamples += current.points;
      nominal += original.length; nominalSamples += original.points;
    }
    if (c.slip_ratio > 0.05 && c.mu_floor <= WET_FLOOR_MU + 1e-6) {
      saturated += current.points; slipping += current.length;
      // Rejected traction must not be turned into a virtual welded foot. These
      // real hip-yaw motors may move only through the remaining authored increment.
      if (old.joints.leg_angles_rad) for (const {link} of cad.visuals.get(id)!.posed.filter(p => p.link.name.endsWith(".hip.yaw"))) {
        const commanded = (p: RobotPacket) => {
          const blend = p.joints.gait_blend ?? Math.min(1, p.velocity.speed_mps / 0.14);
          return link.turn!(0) * (1 - blend) + link.turn!(p.joints.mech_clock_s) * blend;
        };
        const turn = angles[link.name]! - old.joints.leg_angles_rad[link.name]!;
        excessYaw = Math.max(excessYaw, Math.abs(turn) - Math.abs(commanded(r) - commanded(old)));
        openLoopChecks++;
      }
    }
    maxLoss = Math.max(c.slip_ratio, maxLoss);
    maxYawSpeed = Math.max(maxYawSpeed, Math.abs(r.velocity.angular_rps[2]));
    swing = Math.max(swing, soles.left.floorGapM, soles.right.floorGapM);
    if (kind === "optimus") for (const side of ["left", "right"] as const) pinError = Math.max(pinError, motorPins(cad.visuals.get(id)!, side));
    if (kind === "g1") for (const joint of limits) {
      const urdf = joint.sign * angles[joint.name]!;
      limitError = Math.max(limitError, joint.lower - urdf, urdf - joint.upper);
      if (old.joints.leg_angles_rad) worstRate = Math.max(worstRate, Math.abs(angles[joint.name]! - old.joints.leg_angles_rad[joint.name]!) / (dt * joint.velocity));
    }
    previous = soles; oldStraight = unsteered; old = r;
  }
  cad.sync([], "", null, false);
  straight.sync([], "", null, false);
  return {dry, nominal, drySamples, nominalSamples, saturated, slipping, swing, lowestSole, maxLoss, maxYawSpeed, pinError, limitError, worstRate, openLoopChecks, excessYaw};
}

for (const kind of ["g1", "optimus"] as const) {
  test(kind + " engages its gait progressively on a loaded dock withdrawal", () => {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
    const carrier = fleet.robots.find(r => r.archetype_id === kind)!;
    for (const other of [...fleet.robots]) if (other !== carrier) fleet.removeRobot(other.id);
    const [x, y] = carrier.pose.t, yaw = carrier.yaw_rad, dt = 1 / 30;
    const back = [-Math.cos(yaw), -Math.sin(yaw)] as const;
    fleet.setPayload(carrier.id, 3.2, [0.42, 0.08, 1.03]);
    fleet.setTaskPath(carrier.id, [[x + 0.55 * back[0], y + 0.55 * back[1], 0]], "Withdraw loaded tray",
      {yaw, toleranceM: 0.035, faceDockOnApproach: true});
    const period = ARCHETYPE_CATALOG[kind]!.gait_period_s!;
    let prior = 0, peakSlip = 0, earlierSlip = 0, reverseM = 0, engagedUnderAcceleration = false, reachedFullGait = false;
    for (let i = 0; i < 60; i++) {
      const packet = fleet.step(dt, noPrediction), robot = packet.robots[0]!;
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      const blend = robot.joints.gait_blend ?? Math.min(1, robot.velocity.speed_mps / 0.14);
      expect(Math.abs(blend - prior)).toBeLessThanOrEqual(dt * Math.PI / period + 1e-10);
      engagedUnderAcceleration ||= robot.velocity.linear_mps[0] < -0.14 && blend < 0.5;
      reachedFullGait ||= blend === 1;
      const contact = robot.mechanics.contact;
      peakSlip = Math.max(peakSlip, contact.slip_ratio);
      earlierSlip = Math.max(earlierSlip, contact.step_peak_slip_ratio! - contact.slip_ratio);
      reverseM = (robot.pose_blender_m.x - x) * back[0] + (robot.pose_blender_m.y - y) * back[1];
      prior = blend;
    }
    expect(engagedUnderAcceleration).toBe(true);
    // The loaded Gen 2 saturates on the first dry reverse step in the real cooler.
    if (kind === "optimus") {
      expect(peakSlip).toBeGreaterThan(0.2);
      expect(earlierSlip).toBeGreaterThan(0.01);
    }
    expect(reachedFullGait).toBe(true);
    expect(reverseM).toBeGreaterThan(0.4);
  });
  const cadences = [50, 30, 32];
  test.each(cadences)(kind + " steers its actual planted shoes through a native turn while lifting the swing foot at %i Hz", hz => {
    const r = maneuver(kind, false, hz);
    expect(r.maxYawSpeed).toBeGreaterThan(1.3);
    expect(r.swing).toBeGreaterThan(0.035);
    expect(r.drySamples).toBeGreaterThan(20);
    expect(r.nominalSamples).toBeGreaterThan(20);
    expect(r.nominal).toBeGreaterThan(0.08);
    expect(r.dry / r.drySamples).toBeLessThan(0.15 * r.nominal / r.nominalSamples);
    expect(r.lowestSole).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
    if (kind === "optimus") expect(r.pinError).toBeLessThan(2e-7);
    else {
      // The initial acceleration still exceeds the G1's dry traction limit.
      expect(r.maxLoss).toBeGreaterThan(0.2);
      expect(r.limitError).toBeLessThan(1e-8);
      expect(r.worstRate).toBeLessThanOrEqual(1.000001);
    }
  });
  test.each(cadences)(kind + " preserves native traction clipping and measurable CAD travel on a real spill at %i Hz", hz => {
    const r = maneuver(kind, true, hz);
    expect(r.maxLoss).toBeGreaterThan(0.2);
    expect(r.saturated).toBeGreaterThan(4);
    expect(r.slipping).toBeGreaterThan(0.015);
    expect(r.openLoopChecks).toBeGreaterThan(4);
    expect(r.excessYaw).toBeLessThan(1e-9);
    expect(r.lowestSole).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
    if (kind === "g1") {
      expect(r.swing).toBeGreaterThan(0.035);
      expect(r.limitError).toBeLessThan(1e-8);
      expect(r.worstRate).toBeLessThanOrEqual(1.000001);
    }
  });
}

test.each([
  {hz: 30, x: 7.16693667236, y: 12.36502765503, z: -.00002080738, yaw: 1.28981657786, pitch: -.00269779765, roll: .00158876568, time: 56.97391862886},
  {hz: 32, x: 7.16647344323, y: 12.36454316365, z: -.00001836555, yaw: 1.29035472312, pitch: -.00236949747, roll: .00140701557, time: 56.96850460093},
])("the slipping produce carrier steps free of its opposing ankle at $hz Hz", ({hz, ...motion}) => {
  // Loaded cooler-to-sink browser pose and encoder angles. Replaying its payload,
  // path and camera command in the native kitchen drive gives the root steps above.
  const start = {x: 7.16309317257, y: 12.36118080915, z: -.00035181648, yaw: 1.29646432959,
    pitch: .00012541119, roll: -.00072817072, time: 56.92435126733, blend: 1, brace: 0,
    angles: {
      "left.hip.yaw": -.14590471778, "left.hip.roll": -.12617997131, "left.hip.pitch": .16433887320,
      "left.knee": -.77474022207, "left.ankle.pitch": .42569083021, "left.ankle.roll": .00500672087,
      "right.hip.yaw": -.06169706895, "right.hip.roll": .00654767808, "right.hip.pitch": .25017470233,
      "right.knee": -.52454270438, "right.ankle.pitch": .27429174374, "right.ankle.roll": -.00656416409,
    }};
  const rig = humanoidRig("optimus"), from = rig.pose(start, 0);
  const gap = (p: typeof from) => p.gap("left.toe", 0, "right.ankle.roll", 0);
  expect(Math.abs(gap(from))).toBeLessThan(1e-8);
  const next = {...motion, blend: 1, brace: 0}, dt = 1 / hz;
  const motor = driveStance("optimus", start, next, dt, true);
  const after = rig.pose({...next, angles: motor}, 1);
  expect(gap(after)).toBeGreaterThan(.03);
  expect(rig.sweep(from, after).fraction).toBe(1);
  expect(Math.min(after.soles.left.floorGapM, after.soles.right.floorGapM)).toBeGreaterThanOrEqual(-FLOOR_TOLERANCE_M);
  const beforeGait = nominalLegAngles("optimus", {...start, angles: undefined}), nextGait = nominalLegAngles("optimus", next);
  for (const joint of ["left.hip.yaw", "right.hip.yaw"] as const) {
    expect(motor[joint]! - start.angles[joint]).toBeCloseTo(nextGait[joint]! - beforeGait[joint]!, 10);
  }
  // Rounded encoder readings can leave a nanometre-scale gap. Resolve the
  // approach, then demand exactly zero inward travel from actual contact.
  const inward = rig.pose({...start, angles: {...start.angles, "left.hip.roll": start.angles["left.hip.roll"] - .01}}, 2);
  expect(gap(inward)).toBeLessThan(-.001);
  const touch = rig.sweep(from, inward);
  expect(touch.fraction * .01).toBeLessThan(1e-9);
  expect(touch.contacts.some(c => c.gap_m >= 0 && c.gap_m <= gap(from) + 1e-12 &&
    [c.a,c.b].some(s => s.link === "left.toe" && s.shape === 0) &&
    [c.a,c.b].some(s => s.link === "right.ankle.roll" && s.shape === 0))).toBe(true);
  const stopped = rig.sweep({...from, root: touch.root, links: touch.links}, inward);
  expect(stopped.fraction).toBe(0);
  expect(stopped.contacts.some(c => c.toi === 0 && [c.a,c.b].some(s => s.link === "left.toe" && s.shape === 0)
    && [c.a,c.b].some(s => s.link === "right.ankle.roll" && s.shape === 0))).toBe(true);
  rig.dispose();
});

test("Optimus keeps its swinging ankle inside one stride across tiny gait clock ticks", () => {
  // Mid-swing with a small clock advance relative to the linear and yaw step (e.g. decelerating
  // across the 0.015 m/s deadband across internal substeps): steerSwing must bound both the
  // tangential offset and yaw turn rather than kicking the foot backwards into nearby cabinets.
  const rig = humanoidRig("optimus");
  const startTime = OPTIMUS_GAIT.period * 0.78;
  const start: LegSample = {
    x: 13.86, y: 9.545, z: 0, yaw: 0.002, roll: 0, pitch: 0,
    time: startTime, blend: 0.8, brace: 0,
  };
  start.angles = nominalLegAngles("optimus", start);
  const next: LegSample = {
    ...start,
    x: start.x + 0.004,
    y: start.y - 0.002,
    yaw: start.yaw - 0.008,
    time: startTime + 1e-4,
    angles: undefined,
  };
  const motor = driveStance("optimus", start, next, 1 / 30, false);
  const posed = rig.pose({...next, angles: motor}, 1);
  const ankle = posed.links["left.ankle.roll"]!.p;
  expect(Math.hypot(ankle[0] - next.x, ankle[1] - next.y)).toBeLessThan(0.35);
  expect(ankle[2]).toBeLessThan(0.25);
  expect(motor["left.hip.pitch"]!).toBeGreaterThan(-0.6);
  rig.dispose();
});
