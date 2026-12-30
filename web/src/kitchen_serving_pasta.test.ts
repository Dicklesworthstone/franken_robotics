import {beforeAll, expect, test} from "bun:test";
import {Box3, BoxGeometry, Group, InstancedMesh, LatheGeometry, Matrix4, Mesh, MeshBasicMaterial, Object3D, Quaternion, Scene, TorusGeometry, Vector2, Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {CommissaryFleetController, manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {parseStaffManifest} from "./kitchen/kitchen_staff";
import {MealProps} from "./kitchen/meal_props";
import {KitchenMealService, mealStations} from "./kitchen/meal_service";
import {familyBowlProfile} from "./kitchen/family_bowl";
import {cupProfile, type MealUtensil} from "./kitchen/meal_utensils";
import {bowlAperture} from "./kitchen/serving_ladle";
import {pastaContactsSupportWeight, pastaContactsSupportWrench, pastaPairSupportsWeight, pastaPourRoll, ServingPasta} from "./kitchen/serving_pasta";
import {ServiceContacts, type MovingFixtures} from "./kitchen/meal_contacts";
import {kitchenLocalPoseFromThreeMatrix, type RigidPose} from "./kitchen/spatial_contacts";
import {measureKitchenLab, withColdChain} from "./kitchen/meal_thermal";
import {MealWorkcell} from "./kitchen/meal_workcell";
import * as heat from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
const read = (p: string) => Bun.file(new URL(p, dir));
const load = async (p: string) => (await loader.parseAsync(await read(p).arrayBuffer(), "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const station = mealStations(manifest.fixtures), rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
const {createKitchenMovers, addRichKitchenProps} = await import(new URL("kitchen_scene.mjs", dir).href);
heat.initSync({module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
// The walk-ins run on FrankenSim's cold-room twin.
const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href);
cold.initSync({module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer()});
const lab = withColdChain(measureKitchenLab(heat), cold);
beforeAll(async () => {expect(await initKitchenWasm()).toBeTruthy();});

test("two measured elbow faces support the twentieth share while free air and a single downhill face do not", () => {
  // Consecutive sphere/triangle contacts in the fourth family bowl at 5255.033333 s.
  const first = new Vector3(-.200980699671,.931951223647,-.301784153168).normalize();
  const opposite = new Vector3(.070866304991,.793169141169,.604864183362).normalize();
  expect(pastaContactsSupportWeight([])).toBe(false);
  expect(pastaContactsSupportWeight([new Vector3(0,-1,0)])).toBe(false);
  expect(pastaContactsSupportWeight([first])).toBe(false);
  expect(pastaContactsSupportWeight([opposite])).toBe(false);
  expect(pastaContactsSupportWeight([first,first.clone()])).toBe(false);
  expect(pastaContactsSupportWeight([first,opposite])).toBe(true);
  expect(pastaContactsSupportWeight([opposite,first])).toBe(true);
  // A measured P50 elbow is braced by an overhanging neighbor in bowl one.
  const brace = [
    new Vector3(-.55126613633,-.12591015216,-.82477407847).normalize(),
    new Vector3(-.49338912868,.64536666267,.58315438643).normalize(),
    new Vector3(.99187882954,.10867110631,-.06608311561).normalize(),
  ];
  expect(pastaContactsSupportWeight(brace)).toBe(true);
  expect(pastaContactsSupportWeight(brace.slice(1))).toBe(false);
  for (const [slope, supported] of [[.319,true],[.321,false]] as const) {
    const n = new Vector3(slope,1,0).normalize();
    expect(pastaContactsSupportWeight([n])).toBe(supported);
  }
});

test("a shared pasta contact must transmit equal and opposite forces", () => {
  const a = new Vector3(Math.sqrt(3)/2, .5, 0);
  const b = new Vector3(-Math.sqrt(3)/2, .5, 0);
  const joint = new Vector3(-.5, -Math.sqrt(3)/2, 0);
  // The fixture forces can carry the combined weight and each piece can balance if its
  // contact force is chosen independently. No single shared force balances both.
  expect(pastaContactsSupportWeight([a,b])).toBe(true);
  expect(pastaContactsSupportWeight([a,joint])).toBe(true);
  expect(pastaContactsSupportWeight([b,joint.clone().negate()])).toBe(true);
  expect(pastaPairSupportsWeight([a],[b],[joint],1,1)).toBe(false);
});

test("6D wrench equilibrium rejects cantilevered single-point contacts and accepts balanced or clamped support", () => {
  const up = new Vector3(0, 1, 0);
  const scaleL = 0.011, patch = 0.00225;
  expect(pastaContactsSupportWrench([], scaleL, patch)).toBe(false);
  // Single cantilevered horizontal contact 5 mm from COM passes force-only balance, but fails torque balance.
  expect(pastaContactsSupportWeight([up])).toBe(true);
  expect(pastaContactsSupportWrench([{r: new Vector3(0.005, -0.003, 0), n: up}], scaleL, patch)).toBe(false);
  // Single centered contact within the tube patch radius balances both force and torque.
  expect(pastaContactsSupportWrench([{r: new Vector3(0.0015, -0.003, 0), n: up}], scaleL, patch)).toBe(true);
  // Two contacts straddling COM balance even with a zero contact patch radius.
  expect(pastaContactsSupportWrench([
    {r: new Vector3(-0.005, -0.003, 0), n: up},
    {r: new Vector3(0.005, -0.003, 0), n: up},
  ], scaleL, 0)).toBe(true);
  // Clamped cantilever: upper downward contact + lower upward contact create a counter-torque couple.
  expect(pastaContactsSupportWrench([
    {r: new Vector3(0.0029, -0.0038, 0.0043), n: new Vector3(0.1, 0.9, 0.4).normalize()},
    {r: new Vector3(0.0041, -0.0008, 0.0062), n: new Vector3(-0.1, -0.9, -0.4).normalize()},
  ], scaleL, patch)).toBe(true);
  // Single sloped face obeys the Coulomb friction boundary (0.319 supported, 0.321 rejected).
  expect(pastaContactsSupportWrench([{r: new Vector3(0, -0.003, 0), n: new Vector3(0.319, 1, 0).normalize()}], scaleL, patch)).toBe(true);
  expect(pastaContactsSupportWrench([{r: new Vector3(0, -0.003, 0), n: new Vector3(0.321, 1, 0).normalize()}], scaleL, patch)).toBe(false);
});

test("an off-center elbow tips off a settled macaroni tube and never derives support from interior back-faces", () => {
  const ceramic = new LatheGeometry(familyBowlProfile.map(([r, h]) => new Vector2(r, h)), 32);
  const mat = new MeshBasicMaterial();
  const bowls = Array.from({length: 5}, (_, i) => {
    const dish = new Group();
    dish.add(new Mesh(ceramic, mat));
    dish.position.set(i * 0.3, 0.915, 0);
    dish.updateMatrixWorld(true);
    return dish;
  });
  const cookedGeo = new TorusGeometry(0.007, 0.003, 6, 9, Math.PI * 1.17);
  const toolMesh = new Group();
  const rim = new Object3D(); rim.name = "pour_target"; toolMesh.add(rim);
  const lane = new ServingPasta({mesh: toolMesh} as unknown as MealUtensil, () => ({source: toolMesh, bowls, obstructions: []}), new InstancedMesh(cookedGeo, mat, 768));
  let time = 10;
  expect(lane.scoop(time, 1.7904 / 25, 1.7904)).toBe(true);
  const [base, top] = lane["pieces"].splice(0, 2);
  lane["pieces"].length = 0;
  const shell0 = bowls[0]!.children[0] as Mesh<LatheGeometry>;
  // Place a stationary horizontal base elbow on the bowl floor, then drop a cantilevered elbow onto its outer tip.
  base!.p.set(0, 0.915 + 0.015, 0);
  base!.q.setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2);
  lane["pieces"].push(base!);
  lane["settle"](base!, {at: 0, n: new Vector3(0, 1, 0), depth: 0, bowl: 0, interior: true, frame: shell0});

  // A probe placed strictly inside the settled tube centerline faces only back-facing
  // interior triangles of that tube and must derive zero support normals from it.
  top!.p.copy(base!.p);
  top!.q.copy(base!.q);
  top!.state = "air";
  top!.probes = [{offset: new Vector3(0.007, 0, 0), radius: 0.0031}];
  expect(lane["supportNormals"](top!, 0)).toHaveLength(0);

  // Drop top elbow gently so only its edge grazes the base elbow ~6 mm off-center.
  top!.p.set(0.014, 0.915 + 0.024, 0);
  top!.q.setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2);
  const initialQ = top!.q.clone();
  top!.v.set(0, -0.02, 0);
  top!.w.set(0, 0, 0);
  top!.recent.length = 0;
  top!.probes = lane["bands"].map(b => ({offset: b.offset.clone().applyQuaternion(top!.q), radius: b.radius}));
  lane["pieces"].push(top!);
  for (let i = 0; i < 60 && lane["pieces"][1]?.state === "air"; i++) lane.observe(time += 1 / 30);
  expect(lane["pieces"][1]?.state).toBe("dish");
  // The cantilevered elbow must tip off the base elbow rather than freezing perched on top at y = 0.021+ m.
  expect(top!.q.angleTo(initialQ)).toBeGreaterThan(0.05);
  expect(shell0.worldToLocal(top!.p.clone()).y).toBeLessThan(0.018);
});

test("five scooped macaroni portions settle in a family bowl below the ceramic lip across perturbations", () => {
  const ceramic = new LatheGeometry(familyBowlProfile.map(([r, h]) => new Vector2(r, h)), 32);
  const mat = new MeshBasicMaterial();
  const cookedGeo = new TorusGeometry(0.007, 0.003, 6, 9, Math.PI * 1.17);
  cookedGeo.computeBoundingSphere();
  const elbowR = cookedGeo.boundingSphere!.radius;
  const lip = Math.max(...familyBowlProfile.map(([, h]) => h));
  const rimRadius = cupProfile[cupProfile.length - 1]![0];
  const totalKg = 1.7904, portionKg = totalKg / 25;

  for (const eps of [0, 1e-7, -1e-4, 1e-3]) {
    const bowls = Array.from({length: 5}, (_, i) => {
      const dish = new Group();
      dish.add(new Mesh(ceramic, mat));
      dish.position.set(i * 0.3, 0.915, 0);
      dish.updateMatrixWorld(true);
      return dish;
    });
    const shell0 = bowls[0]!.children[0] as Mesh<LatheGeometry>;
    const ap0 = bowlAperture(bowls[0]!);
    const pastaSpread = Math.max(0, ap0.radius * Math.cos(Math.PI / ap0.segments) - rimRadius - 0.01);
    const toolMesh = new Group();
    const rim = new Object3D(); rim.name = "pour_target"; toolMesh.add(rim);
    const lane = new ServingPasta({mesh: toolMesh} as unknown as MealUtensil, () => ({source: toolMesh, bowls, obstructions: []}), new InstancedMesh(cookedGeo, mat, 768));
    let time = 100;
    for (let ord = 0; ord < 5; ord++) {
      toolMesh.position.set(eps, 0.915 + 0.16, 0);
      toolMesh.quaternion.identity();
      toolMesh.updateMatrixWorld(true);
      expect(lane.scoop(time, portionKg, totalKg - ord * portionKg)).toBe(true);
      for (let step = 1; step <= 110; step++) {
        const f = Math.min(1, step / 36);
        const off = lane.servingOffset(ord, pastaSpread, f);
        toolMesh.quaternion.setFromAxisAngle(new Vector3(0, 0, 1), f * pastaPourRoll);
        toolMesh.position.set(off.x + eps, 0.915 + lip + 0.085, off.z);
        toolMesh.updateMatrixWorld(true);
        lane.observe(time += 1 / 30);
      }
    }
    const read = lane.reading(4);
    expect(read.airborneKg).toBe(0);
    expect(read.heldKg).toBe(0);
    expect(read.spilledKg).toBe(0);
    const dishPieces = lane["pieces"].filter(p => p.state === "dish" && p.bowl === 0);
    expect(dishPieces.length).toBe(154);
    const maxY = Math.max(...dishPieces.map(p => shell0.worldToLocal(p.p.clone()).y));
    expect(maxY).toBeLessThan(lip + 2 * elbowR);
    expect(maxY).toBeLessThan(lip);
  }
}, 60_000);

test("ServingPasta.scoop() and observe() reject non-finite inputs without hanging or poisoning state", async () => {
  const {batch, props} = await openServingPass(), lane = props.tools.pasta;
  const stock = batch.pasta.contentsKg, share = stock / 25;
  expect(lane.scoop(Number.POSITIVE_INFINITY, share, stock)).toBe(false);
  expect(lane.scoop(Number.NaN, share, stock)).toBe(false);
  expect(lane.scoop(0, Number.POSITIVE_INFINITY, stock)).toBe(false);
  expect(lane.scoop(0, share, Number.NaN)).toBe(false);
  expect(lane.scoop(0, share, Number.POSITIVE_INFINITY)).toBe(false);
  expect(lane.reading(0).withdrawnKg).toBe(0);

  // Valid scoop still works after rejected non-finite calls.
  expect(lane.scoop(1, share, stock)).toBe(true);
  const piece = lane["pieces"][0]!;
  lane["pieces"].splice(1);
  piece.state = "air";
  piece.probes = lane["bands"].map(b => ({offset:b.offset.clone().applyQuaternion(piece.q), radius:b.radius}));
  piece.p.set(30, 2, 30);

  // Non-finite observe() calls must return immediately without hanging (Infinity) or poisoning prior.time (NaN).
  lane.observe(Number.POSITIVE_INFINITY);
  lane.observe(Number.NaN);
  lane.observe(Number.NEGATIVE_INFINITY);
  expect(piece.p.y).toBe(2);

  // Subsequent finite observe() advances gravity normally.
  lane.observe(1.05);
  expect(piece.p.y).toBeLessThan(2);
  expect(Number.isFinite(piece.p.y)).toBe(true);
});

// Sample material lying strictly inside the rendered, faceted noodle. These
// inscribed spheres are independent of the solver's enclosing band spheres.
function flightClearance(mesh: InstancedMesh<TorusGeometry>) {
  const {radius, tube, arc, tubularSegments, radialSegments} = mesh.geometry.parameters;
  const ring = (k:number) => new Vector3(radius*Math.cos(k*arc/tubularSegments),radius*Math.sin(k*arc/tubularSegments),0);
  const local: Vector3[] = [];
  for (let k=1;k<tubularSegments-1;k++) local.push(ring(k).lerp(ring(k+1),0.5));
  const inside = tube*Math.cos(Math.PI/radialSegments)*Math.cos(arc/(2*tubularSegments));
  const pieces: Vector3[][] = [], matrix = new Matrix4();
  for (let i=0;i<mesh.count;i++) {
    mesh.getMatrixAt(i,matrix); pieces.push(local.map(p=>p.clone().applyMatrix4(matrix)));
  }
  let gap = Infinity;
  for (let i=0;i<pieces.length;i++) for (let j=0;j<i;j++) for (const a of pieces[i]!) for (const b of pieces[j]!) {
    gap = Math.min(gap,a.distanceTo(b)-2*inside);
  }
  return gap;
}

async function openServingPass() {
  const batch = new KitchenMealService(station, lab, "human", "soup-and-broccoli", "pass");
  const room = await load("assets/commissary_catering_3200.glb"), scene = new Scene();
  const {installEquipmentContacts} = await import(new URL("equipment.mjs", dir).href);
  installEquipmentContacts(room, manifest, await load("fixtures/equipment_contacts.glb"));
  const movers: MovingFixtures = createKitchenMovers(room, manifest), cad = new KitchenCadFleet();
  scene.add(room, movers.rack, cad.group);
  const shell = manifest.room_shell;
  const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
  const contacts = new ServiceContacts(room, movers, equipment, manifest.fixtures);
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
  const props = await MealProps.load(station, id => load("meal/" + id + ".glb"));
  const cell = new MealWorkcell({scene, controller: fleet, contacts, cadFleet: cad, manifest}, station, rigs, lab, props);
  cell.start("human", "soup-and-broccoli", batch);
  return {batch, fleet, props, cell, contacts};
}

test("an unsupported elbow falls and a single surface above the friction angle cannot arrest it", async () => {
  const {batch,props} = await openServingPass(), lane = props.tools.pasta;
  expect(lane.scoop(0, batch.pasta.contentsKg/25, batch.pasta.contentsKg)).toBe(true);
  const piece = lane["pieces"][0]!;
  lane["pieces"].splice(1);
  piece.state = "air";
  piece.probes = lane["bands"].map(b => ({offset:b.offset.clone().applyQuaternion(piece.q),radius:b.radius}));
  piece.p.set(30,2,30);
  lane.observe(.02);
  expect(piece.state).toBe("air");
  expect(piece.p.y).toBeLessThan(2);
  expect(lane.reading(0).spilledKg).toBe(0);

  // A gentle but genuinely unsupported face. The displacement in 0.2 s is small enough
  // to fool a positional quiet timer. The actual static-friction cone misses vertical.
  const incline = new Mesh(new BoxGeometry(2,.015,1));
  incline.position.set(30,1.2,30);incline.rotation.z=-Math.atan(.32005);incline.updateMatrixWorld();
  lane["surfaces"].push({mesh:incline,bowl:-1,matrix:new Matrix4(),bounds:new Box3(),triangles:[]});
  const normal = new Vector3(0,1,0).applyQuaternion(incline.quaternion);
  const radius = Math.max(...piece.probes.map(b=>b.radius-b.offset.dot(normal)));
  piece.p.copy(incline.localToWorld(new Vector3(0,.0075,0))).addScaledVector(normal,radius+1e-6);
  piece.v.set(0,0,0);
  for(let i=1;i<=72;i++)lane.observe(.02+i/120);
  expect(piece.state).toBe("air");
  expect(lane.reading(0).spilledKg).toBe(0);
  expect(lane.reading(0).settledKgByBowl.reduce((a,b)=>a+b,0)).toBe(0);
  // Removing the real support lets gravity carry the same elbow to the floor.
  incline.position.x+=4;
  for(let i=73;i<=255;i++)lane.observe(.02+i/120);
  expect(lane["pieces"][0]?.state).toBe("spill");
  expect(lane.reading(0).spilledKg).toBeCloseTo(piece.kg,10);
}, 45_000);

test("the final elbow of the twentieth portion settles in the measured fourth-bowl pile at 30 and 32 Hz", async () => {
  const {batch,props}=await openServingPass(), lane=props.tools.pasta, kg=.0023872110552083455;
  // The five neighbors whose swept bounds reach this elbow in the raw P95 shift.
  // Rows are accepted kitchen-world position (Three axes) and orientation.
  const neighbors=[
    [6.050518087004801,.934413022219305,-14.278788899129705,-.33381037854321194,-.6233543383797353,.1143608364291403,.6977976777628507],
    [6.043690195625742,.9353721160908999,-14.273644755552285,.6672111897786324,.23415641830661366,-.5556816803408897,-.4372846557261359],
    [6.048226352281588,.9494731979748993,-14.258485958006684,-.6501511543535298,.27803502745656467,.7051239179741341,-.05291748577556081],
    [6.037216509116083,.935750766371942,-14.272347099644909,-.3993392800655157,.5835478895487117,.5665497401993409,-.423109196165788],
    [6.030051097492177,.9507884975527251,-14.267991037735591,-.6885960816257393,-.1607340547913797,.5996548894699274,.37471857911612677],
  ];
  const settle=lane["settle"].bind(lane);
  for(const hz of [30,32]) {
    lane.reset();
    // Retain the working-clock magnitude: this selects the original substep sequence at 30 Hz.
    let time=1166.0333333;
    expect(lane.scoop(time,batch.pasta.contentsKg/25,batch.pasta.contentsKg)).toBe(true);
    const pieces=lane["pieces"].splice(0), bowl=lane["bowls"][3]!.shell;
    const at=bowl.getWorldPosition(new Vector3());
    expect(at.distanceTo(new Vector3(6.085,.915,-14.231))).toBeLessThan(1e-9);
    for(const [i,pose] of neighbors.entries()){
      const p=pieces[i]!;
      p.p.fromArray(pose);p.q.fromArray(pose,3);p.kg=kg;lane["pieces"].push(p);
      settle(p,{at:0,n:new Vector3(0,1,0),depth:0,bowl:3,interior:true,frame:bowl});
    }
    const p=pieces[neighbors.length]!;
    p.p.set(6.04636429943199,.952704727045172,-14.276851569299918);
    p.q.set(-.7060775802677226,.03813726056336142,.6804906545703532,.19217822208151542);
    p.v.set(.002073785478314487,-.038317031065390486,.006341069002506425);
    p.state="air";p.kg=kg;
    p.probes=lane["bands"].map(b=>({offset:b.offset.clone().applyQuaternion(p.q),radius:b.radius}));
    lane["pieces"].push(p);
    const start=p.p.clone(), before=lane.reading(19).settledKgByBowl[3]!;
    let supporting:Vector3[]=[];
    lane["settle"]=(piece,hit)=>{
      if(piece===p) supporting=lane["supportNormals"](piece,hit.bowl);
      settle(piece,hit);
    };
    for(let i=0;i<5;i++)lane.observe(time+=1/hz);
    const read=lane.reading(19);
    expect(lane["pieces"][neighbors.length]?.state).toBe("dish");
    expect(p.p.distanceTo(start)).toBeLessThan(.0002);
    expect(pastaContactsSupportWeight(supporting)).toBe(true);
    expect(supporting.length).toBeGreaterThan(1);
    expect(read.settledKgByBowl[3]!-before).toBeCloseTo(kg,12);
    expect(read.airborneKg).toBe(0);expect(read.spilledKg).toBe(0);
    lane["settle"]=settle;
  }
},45_000);

test("a pair braced between two real elbows arrests while the neighbors above continue to fall", async () => {
  const {batch, props} = await openServingPass();
  const lane = props.tools.pasta, kg = .0023872110552083364;
  // Two stationary tube meshes touch these incoming pieces in the 30 Hz P95 shift.
  // Rows contain kitchen-world position and quaternion, followed by observed velocity for mobile pieces.
  const ground = [
    [6.01793591007605,.9519576394255284,-14.222426631247064,.5464009825585384,.448827323431923,-.3719581067188225,-.6013710725052785],
    [6.04445688688997,.9691599341565004,-14.230294738966675,-.22031962213734022,.6719071841417232,.4257090602814768,-.5645987920588053],
  ];
  const flight = [
    [6.028557384906618,.963912539684824,-14.218650534089905,-.33381037854321194,-.6233543383797353,.1143608364291403,.6977976777628507,-.00006040179325447343,-.04108582728726678,.0000008070308991499642],
    [6.036331737289362,.9647249041260229,-14.23002186159674,.46002195566223575,-.5370100560591877,-.6089285654060299,.359452364344087,-.00007262784291060325,-.041073630445144345,-.0000007951957848315678],
    [6.055052024127408,1.0189051728664884,-14.231495549911092,.6672111897786324,.23415641830661366,-.5556816803408897,-.4372846557261359,0,-.04112913909912723,0],
    [6.0532102552579605,1.0718932393884384,-14.227242931466101,.023539207450761143,.7067148687501841,.20619838973949695,-.6763743224493657,0,-.04112913909912723,0],
  ];
  let time = 0;
  for (let i = 0; i < 3450; i++) time += 1/30;
  for (const anchored of [true, false]) {
    lane.reset();
    expect(lane.scoop(time, batch.pasta.contentsKg/25, batch.pasta.contentsKg)).toBe(true);
    const pieces = lane["pieces"].splice(0);
    if (anchored) for (const [i, pose] of ground.entries()) {
      const p = pieces[i]!;
      p.p.fromArray(pose); p.q.fromArray(pose, 3);
      lane["pieces"].push(p);
      lane["settle"](p, {at:0, n:new Vector3(0,1,0), depth:0, bowl:3, interior:true, frame:lane["bowls"][3]!.shell});
    }
    const air = flight.map((pose, i) => {
      const p = pieces[i + ground.length]!;
      p.p.fromArray(pose); p.q.fromArray(pose, 3); p.v.fromArray(pose, 7);
      p.state = "air"; p.kg = kg;
      p.probes = lane["bands"].map(b => ({offset:b.offset.clone().applyQuaternion(p.q), radius:b.radius}));
      lane["pieces"].push(p);
      return p;
    });
    const before = lane.reading(19).settledKgByBowl[3]!;
    lane.observe(time + 1/30);
    for (const [i, p] of air.entries()) {
      if (anchored && i < 2) {
        expect(p.state).toBe("dish");
        expect(p.p.distanceTo(new Vector3().fromArray(flight[i]!))).toBeLessThan(.000002);
      } else {
        expect(p.state).toBe("air");
        const drop = flight[i]![1]! - p.p.y;
        expect(drop).toBeGreaterThan(.003);
        if (i >= 2) {
          const dt = 1/30;
          expect(drop).toBeCloseTo(-flight[i]![8]! * dt + .5 * 9.80665 * dt * dt, 9);
        }
      }
    }
    const measured = lane.reading(19);
    expect(measured.settledKgByBowl[3]! - before).toBeCloseTo(anchored ? 2*kg : 0, 12);
    expect(measured.airborneKg).toBeCloseTo(anchored ? 2*kg : 4*kg, 12);
    expect(measured.spilledKg).toBe(0);
  }
}, 45_000);

// Both cases start at the public cooked-inventory opening. The P50 cook still has to walk,
// grip the original steel, immerse it, clear the GN and roll it over the table.
for (const moved of [false, true]) {
  test(moved ? "moving the real ceramic after release makes an unfunded macaroni share spill" :
    "the real cook delivers a funded macaroni share after visible gravitational flight and ceramic contact", async () => {
    const {batch, fleet, props, cell, contacts} = await openServingPass();
    const bowl = props.physical(batch).find(p => p.id === "service-bowl-1")!.mesh;
    const oldFill = bowl.getObjectByName("pasta-in-bowl") as InstancedMesh;
    const steel = props.physical(batch).find(p => p.id === "service-ladle")!.mesh;
    const rim = steel.getObjectByName("pour_target")!;
    const cooked = props.tools.pasta.root.getObjectByName("cooked macaroni at the family bowls") as InstancedMesh;
    const flight = props.tools.pasta.root.getObjectByName("macaroni in flight") as InstancedMesh<TorusGeometry>;
    expect(cooked.geometry).toBe(props.pastaDrain.cookedElbows.geometry);
    const sourceCount = props.pastaDrain.cookedElbows.count;
    expect(sourceCount).toBe(768);
    const stock = batch.pasta.contentsKg, dt = 1 / 30, m = new Matrix4(), vertex = new Vector3();
    let packet = fleet.snapshot(), peakHeld = 0, peakAir = 0, sawMovingSteel = false, shifted = false;
    const bowlFloorY = bowl.getWorldPosition(new Vector3()).y;
    let minY = Infinity, maxY = -Infinity, frames = 0, closestTubes = Infinity;
    let firstDischargingRim: Vector3 | undefined, spreadM = 0;
    for (let tick = 0; tick < 30 / dt; tick++) {
      cell.beforeStep(dt, packet);
      packet = fleet.step(dt, {source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0});
      cell.afterStep(packet);
      cell.syncVisuals();
      const r = batch.pastaAtPass;
      if (!r) continue;
      const bowls = r.settledKgByBowl.reduce((a, b) => a + b, 0);
      expect(batch.pasta.contentsKg + r.heldKg + r.airborneKg + bowls + r.spilledKg).toBeCloseTo(stock, 8);
      expect(batch.pastaInLadle.contentsKg).toBeCloseTo(r.heldKg, 8);
      expect(batch.pastaInFlight.contentsKg).toBeCloseTo(r.airborneKg, 8);
      expect(oldFill.count).toBe(0);
      const held = rim.getObjectByName("spoonful-pasta") as InstancedMesh | undefined;
      expect(props.pastaDrain.cookedElbows.count + (held?.count ?? 0) + flight.count + cooked.count).toBe(sourceCount);
      if (flight.count > 1) closestTubes = Math.min(closestTubes,flightClearance(flight));
      peakHeld = Math.max(peakHeld, r.heldKg); peakAir = Math.max(peakAir, r.airborneKg);
      if (bowls > 0 && r.heldKg > 0) {
        const at = bowl.worldToLocal(rim.getWorldPosition(new Vector3()));
        firstDischargingRim ??= at;
        spreadM = Math.max(spreadM, Math.hypot(at.x - firstDischargingRim.x, at.z - firstDischargingRim.z));
      }
      if (r.heldKg > 0) {
        expect(held?.geometry).toBe(cooked.geometry);
        expect(held!.count).toBeGreaterThan(0);
        sawMovingSteel ||= Boolean(contacts.last?.agents.get("chef-prep")?.carried["service-ladle"]);
      }
      if (r.airborneKg > 1e-7 && !bowls) {
        expect(batch.portionsServed("pasta")).toBe(0);
        for (let i = 0; i < flight.count; i++) {
          flight.getMatrixAt(i,m); vertex.setFromMatrixPosition(m);
          expect(vertex.toArray().every(Number.isFinite)).toBe(true);
          minY = Math.min(minY,vertex.y); maxY = Math.max(maxY,vertex.y);
        }
        frames++;
        // Put the dish beneath the stainless table. The hand can finish its accepted
        // pour, but the real tabletop now intercepts it before it can reach ceramic.
        if (moved && !shifted) { bowl.position.y -= 0.55; bowl.updateWorldMatrix(true, true); shifted = true; }
      }
      if (r.heldKg < 1e-8 && r.airborneKg < 1e-8) break;
    }
    expect(sawMovingSteel).toBe(true);
    expect(peakHeld).toBeCloseTo(stock / 25, 8);
    // The narrowing steel outlet meters the elbows: multiple pieces fly, while their neighbours still occupy the cup.
    expect(peakAir).toBeGreaterThan(stock / 768);
    expect(peakAir).toBeLessThan(peakHeld);
    expect(frames).toBeGreaterThan(2);
    expect(maxY).toBeGreaterThan(bowlFloorY + 0.11); expect(maxY - minY).toBeGreaterThan(0.07);
    const receipt = batch.pastaAtPass!;
    expect(receipt.airborneKg + receipt.heldKg).toBeLessThan(1e-8);
    for (let i = 0; i < cooked.count; i++) {
      cooked.getMatrixAt(i,m);
      expect(m.determinant()).toBeCloseTo(1,5);
    }
    if (moved) {
      expect(shifted).toBe(true);
      expect(batch.portionsServed("pasta")).toBe(0);
      expect(batch.familyPasta[0]!.contentsKg).toBe(0);
      expect(receipt.settledKgByBowl.every(kg => kg === 0)).toBe(true);
      expect(receipt.spilledKg).toBeCloseTo(stock / 25, 8);
      expect(batch.servingPastaSpilledHeatJ).toBeGreaterThan(0);
    } else {
      // The gripped outlet moves by more than a whole macaroni diameter while
      // some of this spoonful is in the dish and some is still in the steel.
      const {radius, tube} = flight.geometry.parameters;
      expect(spreadM).toBeGreaterThan(2 * (radius + tube));
      expect(batch.portionsServed("pasta")).toBe(1);
      expect(receipt.spilledKg).toBe(0);
      expect(batch.dishes[0]!.pastaKg).toBeCloseTo(stock / 25, 8);
      expect(batch.familyPasta[0]!.temperatureC).toBeGreaterThan(60);
      expect(closestTubes).toBeLessThan(0.004);
      expect(closestTubes).toBeGreaterThan(-0.00001);
    }
  }, 90000);
}

async function serveAllPasta(seat: RigidPose, hz: number, seconds: number, worker?: string) {
  const {batch, fleet, props, cell, contacts} = await openServingPass();
  if (worker) batch.assignments.set(worker, {id:"serve", station:"pass", worker, progress:0, phase:"collect"});
  props.accept("pasta-pan", seat);
  const stock = batch.pasta.contentsKg, source = props.pastaDrain.cookedElbows;
  const originalCount = source.count, dt = 1/hz;
  let packet = fleet.snapshot(), supported = false;
  for (let tick = 0; tick < seconds/dt && batch.portionsServed("pasta") < 25; tick++) {
    cell.beforeStep(dt, packet);
    packet = fleet.step(dt, {source:"idle", frame_seq:0, latency_ms:0, collision_risk:0, steering_rad:0, accel_mps2:0, speed_mps:0});
    cell.afterStep(packet);
    cell.syncVisuals();
    if (tick === 0) supported = contacts.world.restingSupport("pasta-pan", seat, "fx_preptable_prep_4", .002, .88) !== null;
    if (batch.pastaAtPass?.spilledKg) break;
  }
  expect(supported).toBe(true);
  expect(batch.pastaAtPass?.spilledKg).toBe(0);
  expect(batch.portionsServed("pasta")).toBe(25);
  expect(batch.pasta.contentsKg + batch.pastaInLadle.contentsKg + batch.pastaInFlight.contentsKg).toBeLessThan(1e-8);
  for (const dish of batch.familyPasta) expect(dish.contentsKg).toBeCloseTo(stock/5, 8);
  const served = props.tools.pasta.root.getObjectByName("cooked macaroni at the family bowls") as InstancedMesh;
  expect(source.count).toBe(0);
  expect(served.count).toBe(originalCount);
}

test("a P50 rolls the actual drained macaroni into all five family bowls from a delivered hotel at 32 Hz", async () => {
  // The loaded pan's measured resting pose on prep-4 in the three-camera raw service.
  await serveAllPasta({p:[5.74992339377742,13.903919800537793,.9147837919539832],
    q:[-.0006758362819689767,.0004416393494515217,.7102925257989442,.7039061556728717]}, 32, 280);
}, 180000);

for (const hz of [30,32]) test(`P95 rolls all five family bowls at ${hz} Hz from a physically supported hotel`, async () => {
  // Pose deposited by the loaded robot in the native raw P95 service shift.
  const seat = kitchenLocalPoseFromThreeMatrix(new Matrix4().fromArray([
    -.0017367870080597925,-.003041407598280024,-.9999938666865461,0,
    .00008741706513696549,.9999953706126354,-.0030415639981145213,0,
    .9999984879634295,-.00009269907781681084,-.0017365130968738374,0,
    5.751182709329131,.9148821322942773,-13.91095736364482,1,
  ]));
  await serveAllPasta(seat, hz, 300, "chef-line");
}, 180000);
