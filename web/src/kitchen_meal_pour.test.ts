import {expect,test} from "bun:test";
import {Box3,BoxGeometry,CylinderGeometry,Group,InstancedMesh,Matrix4,Mesh,Quaternion,Raycaster,Scene,Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {MeshoptDecoder} from "three/examples/jsm/libs/meshopt_decoder.module.js";
import {addPack} from "./figures/three-kit";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {MealProps} from "./kitchen/meal_props";
import {vegetableGripReading} from "./kitchen/meal_panel";
import {VEGETABLE_POUR_COOK_STANCE,vegetablePourStance,type PourWrenchContext} from "./kitchen/meal_pour";
import {DEFAULT_P50_GRASP_CAPACITY,rotateInertiaWorld,solveGraspWrench,solveLinearProgram,solveMinimumFreeCouple,type GraspCapacityLimits,type WrenchPadContact} from "./kitchen/pour_wrench";
import {stockpotOpening} from "./kitchen/meal_pot_filler";
import {KitchenMealService,mealStations,type MealRole} from "./kitchen/meal_service";
import {measureKitchenLab,withColdChain,withRangeBurners} from "./kitchen/meal_thermal";
import {ServiceContacts,visibleSolids} from "./kitchen/meal_contacts";
import {KitchenStaffCrew,parseStaffManifest,worldToCookLocal,type StaffPreset} from "./kitchen/kitchen_staff";
import {handModel} from "./kitchen/staff_hand_contacts";
import {MealWorkcell,sideGripCarry} from "./kitchen/meal_workcell";
import {KitchenWalkMap} from "./kitchen/meal_navigation";
import {solidsFootprint} from "./kitchen/meal_traffic";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {CommissaryFleetController,manifestFromKitchenFiles} from "./kitchen/lie_fleet";
import {composePose,interpolatePose,kitchenLocalPoseFromThreeMatrix,planarPose,solidGap,SpatialContactWorld,staffAgentDef,transformPoint,vesselAgentDef,type RigidPose} from "./kitchen/spatial_contacts";
import * as wasm from "../static/kitchen/thermal/fs_kitchen_engine.js";

const directory=new URL("../static/kitchen/",import.meta.url),loader=new GLTFLoader();
const bytes=(p:string)=>Bun.file(new URL(p,directory)).arrayBuffer();
const read=async(p:string)=>(await loader.parseAsync(await bytes(p),"")).scene;
const scene=await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json",directory)).json();
const stations=mealStations(scene.fixtures);
wasm.initSync({module:await bytes("thermal/fs_kitchen_engine_bg.wasm")});
const lab=measureKitchenLab(wasm);
const ready=()=>MealProps.load(stations,id=>read("meal/"+id+".glb"));
const asPose=(p:Vector3)=>planarPose(p.x,-p.z,0,p.y);

test("the fitted chute clears the physical GN wall, and both rear bearings sit beneath the steel floor",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human");
  batch.completed.add("knife");props.update(batch);
  const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
  props.accept("produce",pour.parkedPose());
  const sheet=tray.getObjectByName("diced vegetable pour chute") as Mesh;
  const cut=sheet.parent!,boxes=cut.children.filter((m):m is Mesh<BoxGeometry>=>
    m instanceof Mesh&&m.geometry instanceof BoxGeometry);
  const wall=boxes.find(m=>m.position.x>0&&m.geometry.parameters.width===.008)!;
  const floor=boxes.find(m=>m.geometry.parameters.height===.012)!;
  wall.geometry.computeBoundingBox();floor.geometry.computeBoundingBox();
  const localWall=wall.geometry.boundingBox!.clone().applyMatrix4(wall.matrix);
  const localFloor=floor.geometry.boundingBox!.clone().applyMatrix4(floor.matrix);
  const up=new Vector3(0,1,0).applyQuaternion(tray.getWorldQuaternion(new Quaternion())),ray=new Raycaster();
  for(const x of [localWall.min.x,localWall.max.x])for(const z of [-.04,0,.04]){
    ray.set(tray.localToWorld(new Vector3(x,-.01,z)),up);
    const bottom=ray.intersectObject(sheet)[0];
    expect(bottom).toBeDefined();
    expect(tray.worldToLocal(bottom!.point).y-localWall.max.y).toBeGreaterThan(.001);
  }
  const pads=pour.rack.children.filter(m=>m.name==="rear supporting pad");
  expect(pads).toHaveLength(2);
  for(const pad of pads){
    const bounds=new Box3().setFromObject(pad,true),centre=bounds.getCenter(new Vector3());
    const point=tray.worldToLocal(centre.setY(bounds.max.y));
    expect(point.x).toBeGreaterThan(localFloor.min.x+(bounds.max.x-bounds.min.x)/2);
    expect(point.x).toBeLessThan(localFloor.max.x-(bounds.max.x-bounds.min.x)/2);
    expect(point.z).toBeGreaterThan(localFloor.min.z+(bounds.max.z-bounds.min.z)/2);
    expect(point.z).toBeLessThan(localFloor.max.z-(bounds.max.z-bounds.min.z)/2);
    expect(Math.abs(point.y-localFloor.min.y)).toBeLessThan(.002);
  }
});

for(const {role,setup} of [{role:"cook",setup:"open"},{role:"humanoid",setup:"open"},
  {role:"cook",setup:"rear pad first"},{role:"cook",setup:"roller absent"},
  {role:"cook",setup:"closed"},{role:"cook",setup:"partial"},{role:"cook",setup:"parked"},
  {role:"cook",setup:"pot moved"}] as const){
  const covered=setup==="closed"||setup==="pot moved";
  const name=setup==="rear pad first"?"the P50 cook rocks the stopped carrier from its rear pad onto the roller before pouring":
    setup==="roller absent"?"a carrier resting on the rear pads cannot pour without the registered front roller":
    setup==="closed"?"an actual closed stockpot lid refuses every released parcel and preserves the full outside mass":
    setup==="partial"?"a partly covered kettle catches only chopped pieces whose paths clear the lid":
    setup==="parked"?"the visible lid parked beside the kettle leaves all four chopped vegetables a clear path":
    setup==="pot moved"?"moving the open kettle away from the tipping rest prevents the chopped vegetables entering it":
    role+" tips the accepted carrier on its surveyed rest and returns it only after the airborne mass enters the open pot";
  test(name,async()=>{
    const props=await ready(),batch=new KitchenMealService(stations,lab,"hybrid");
    const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
    batch.completed.add("knife");batch.lots.produce.holder=role;props.update(batch);
    const world=new SpatialContactWorld({skin_m:0.0015});
    world.addFixturesFromGltf(await read("assets/commissary_catering_3200.glb"));
    let deckY=0,checkedLanding=false;
    for(const prop of props.physical(batch).filter(p=>p.id==="stockpot-soup"||p.id==="soup-tipping-rest")){
      if(setup==="roller absent"&&prop.id==="soup-tipping-rest")prop.mesh.getObjectByName("transverse tipping roller")!.visible=false;
      if(prop.id==="stockpot-soup"){
        deckY=stockpotOpening(prop.mesh,"20qt").fixtureFloor;
        const lid=prop.mesh.getObjectByName("asset_nsf_stockpot_20qt_lid")!;
        if(setup==="closed"||setup==="partial"||setup==="parked")lid.traverse(node=>{node.visible=true;});
        if(setup==="partial")lid.position.x+=0.16;
        if(setup==="parked")lid.position.x+=0.45;
        if(setup==="pot moved")prop.mesh.position.x+=0.60;
        prop.mesh.updateWorldMatrix(true,true);
      }
      world.registerAgent(vesselAgentDef(prop.id,[0,0,0],visibleSolids(prop.mesh)));
      world.detachVessel(prop.id,kitchenLocalPoseFromThreeMatrix(prop.mesh.matrixWorld));
    }
    const source=visibleSolids(tray),park=pour.parkedPose();
    world.registerAgent(vesselAgentDef("carrier",[0,0,0],source));
    const hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};props.accept("produce",hover);
    const amount=batch.lots.produce.kg,dt=1/30,phases=new Set<string>();
    const contact={world,carrier:"carrier",holder:role,baseShape:props.produceBaseShape};
    let actual=hover,maxAir=0,firstRelease=false,delta=0,spilled=0,lastContact="",receipt="",frozen=false,positioned=false;
    if(setup==="rear pad first"||setup==="roller absent"){
      phases.add("approach");
      pour.observe(dt,amount,role,props.cargoGripWorld("produce",new Vector3(),role)!,contact);
      const from:RigidPose={p:[14.374134958822772,8.193026580616992,deckY+0.3393460231650062],
        q:[.0004311103012375708,-.004347030636870311,.0000018739650195775948,.999990458687001]};
      const to:RigidPose={p:[14.374924663012372,8.19299223994219,deckY+0.3343302233971645],q:from.q};
      const blocked=world.resolve([{id:"carrier",root:{from,to},links:{body:{from,to}}}]).agents.get("carrier")!;
      expect(blocked.fraction).toBe(0);
      expect(blocked.contacts.some(c=>c.b.fixture==="vessel:soup-tipping-rest"&&c.normal[2]>.99)).toBe(true);
      if(setup==="rear pad first"){
        const pad=blocked.contacts.find(c=>c.a.shape===props.produceBaseShape&&c.b.shape===10);
        expect(pad?.gap_m).toBeCloseTo(.000740216598,8);
        const roller=world.fixtureSolids("vessel:soup-tipping-rest")[0]!;
        expect(solidGap(source[props.produceBaseShape]!,from,roller.solid,null).gap).toBeCloseTo(.001997898085,8);
      }
      actual=from;props.accept("produce",actual);
      const pinch=props.cargoGripWorld("produce",new Vector3(),role)!;
      pour.observe(dt,amount,role,pinch,contact);
      if(setup==="roller absent"){
        for(let i=0;i<3;i++)expect(pour.observe(dt,amount,role,pinch,contact).enteredKg).toBe(0);
        expect(pour.plan(role).phase).toBe("seat");
        expect(pour.motion({from:asPose(pinch),to:asPose(pour.plan(role).target)},role,dt,role)).toBeNull();
        return;
      }
      expect(pour.plan(role).key).toBe("seat/rear-pad");
      const still=pour.motion({from:asPose(pinch),to:asPose(pinch)},role,dt,role)!;
      expect(new Quaternion(...from.q).angleTo(new Quaternion(...still.to.q))).toBeLessThan(1e-7);
      const other=pour.motion({from:asPose(pinch),to:asPose(pour.plan(role).target)},role,dt,"relief-cook")!;
      expect(other.to).toEqual(other.from);
      // Losing the working hand revokes the bearing pair and its stored wrist offset.
      pour.observe(dt,amount,role,pinch.clone().addScalar(1),contact);
      expect(pour.plan(role).key).toBe("seat");
      const again=world.resolve([{id:"carrier",root:{from,to},links:{body:{from,to}}}]).agents.get("carrier")!;
      expect(again.fraction).toBe(0);
      pour.observe(dt,amount,role,pinch,contact);
    }
    for(let k=0;k<660;k++){
      const plan=pour.plan(role),pinch=props.cargoGripWorld("produce",new Vector3(),role)!;
      phases.add(plan.phase);
      const motion=plan.target.clone().sub(pinch).clampLength(0,0.20*dt);
      const destination=pinch.clone().add(motion);
      const proposed=pour.motion({from:asPose(pinch),to:asPose(destination)},role,dt,role);
      if(plan.phase==="tilt"&&!frozen){
        if(setup==="rear pad first"){
          const roller=world.fixtureSolids("vessel:soup-tipping-rest")[0]!;
          const front=solidGap(source[props.produceBaseShape]!,actual,roller.solid,null);
          expect(front.n[2]).toBeGreaterThan(.99);
          expect(front.gap).toBeGreaterThanOrEqual(0);
          expect(front.gap).toBeLessThanOrEqual(world.skin);
        }
        const still=pour.motion({from:asPose(pinch),to:asPose(pinch)},role,dt,role)!;
        expect(Math.abs(still.to.q.reduce((s,x,i)=>s+x*actual.q[i]!,0))).toBeCloseTo(1,7);
        for(let j=0;j<25;j++)expect(pour.observe(dt,amount,role,pinch,contact).enteredKg).toBe(0);
        // A fast wrist can reach the 6° waypoint before the rate-limited metal. The next
        // stationary wrist observation must still turn the loaded carrier about its real bearing.
        const end=asPose(plan.target),first=pour.motion({from:asPose(pinch),to:end},role,dt/4,role)!;
        const step=world.resolve([{id:"carrier",root:first,links:{body:first}}]).agents.get("carrier")!;
        actual=interpolatePose(first,step.fraction);props.accept("produce",actual);
        const next=pour.motion({from:end,to:end},role,dt/4,role)!;
        expect(new Quaternion(...actual.q).angleTo(new Quaternion(...next.to.q))).toBeGreaterThan(0.004);
        frozen=true;
        continue;
      }
      const to=proposed?.to??{q:actual.q,p:[actual.p[0]+motion.x,actual.p[1]-motion.z,actual.p[2]+motion.y] as [number,number,number]};
      const advance={from:actual,to};
      const resolve=world.resolve([{id:"carrier",root:advance,links:{body:advance}}]).agents.get("carrier")!;
      actual=interpolatePose(advance,resolve.fraction);props.accept("produce",actual);
      const accepted=props.cargoGripWorld("produce",new Vector3(),role)!;
      // This fixture supplies the accepted pinch exactly. The live workcell supplies accepted staff/motor FK.
      const report=pour.observe(dt,amount,role,accepted,contact);
      if(setup==="pot moved"&&!checkedLanding&&report.spilledKg>0){
        const transform=new Matrix4();
        let gap=Infinity;
        for(const mesh of pour.piecesInWorld.children){
          if(!(mesh instanceof InstancedMesh))continue;
          for(let i=0;i<mesh.count;i++){
            mesh.getMatrixAt(i,transform);transform.premultiply(mesh.matrixWorld);
            const bottom=mesh.geometry.boundingBox!.clone().applyMatrix4(transform).min.y;
            gap=Math.min(gap,Math.abs(bottom-deckY));
          }
        }
        expect(gap).toBeLessThan(0.000005);
        checkedLanding=true;
      }
      if(report.airborneKg>1e-7&&!firstRelease){firstRelease=true;expect(report.receivedKg).toBe(0);}
      if(report.airborneKg>0)expect(report.onTrayKg).toBeLessThan(amount-1e-9);
      maxAir=Math.max(maxAir,report.airborneKg);delta+=report.enteredKg;
      spilled+=report.spilledKg;
      expect(report.onTrayKg+report.airborneKg+report.receivedKg+report.spilledTotalKg).toBeCloseTo(amount,9);
      if(resolve.contacts.length)lastContact=JSON.stringify(resolve.contacts[0]);
      receipt=JSON.stringify({phase:plan.phase,report,lastContact,accepted:actual,role});
      if(report.complete){positioned=true;break;}
    }
    if(setup==="partial"){
      expect(positioned).toBe(false);expect(firstRelease).toBe(true);
      expect(delta,receipt).toBeGreaterThan(0);expect(spilled,receipt).toBeGreaterThan(0);
      expect(delta+spilled).toBeCloseTo(amount,10);expect(pour.onTray).toBe(0);return;
    }
    if(covered){
      if(setup==="pot moved")expect(checkedLanding).toBe(true);
      expect(positioned).toBe(false);expect(firstRelease).toBe(true);expect(delta).toBe(0);
      expect(spilled).toBeCloseTo(amount,10);expect(pour.onTray).toBe(0);
      expect(pour.plan(role).phase).toBe("drain");return;
    }
    expect(positioned,receipt).toBe(true);expect(frozen).toBe(true);expect(firstRelease).toBe(true);
    expect([...phases]).toEqual(["approach","seat","tilt","drain","lower"]);
    expect(maxAir).toBeGreaterThan(0.10);expect(delta).toBeCloseTo(amount,10);expect(pour.onTray).toBe(0);
    expect(pour.plan(role).phase).toBe("parked");
    expect(world.restingSupport("carrier",actual,"vessel:soup-tipping-rest",0.002,0.88)).not.toBeNull();
    expect(pour.observe(dt,amount,role,props.cargoGripWorld("produce",new Vector3(),role)!,contact).enteredKg).toBe(0);
    batch.lots.produce.kg=0;batch.lots.produce.at="soup";batch.lots.produce.holder=null;props.update(batch);
    expect(tray.visible).toBe(true);expect(props.physical(batch).find(p=>p.id==="produce")?.holder).toBeNull();
  },20000);
}

test("a wrong or absent grip cannot arm the pour; the cooked-inventory opening retains the original empty carrier",async()=>{
  const props=await ready(),pour=props.vegetablePour,batch=new KitchenMealService(stations,lab,"human");
  props.update(batch);const wrong=new Vector3(-35,0,-30),role:MealRole="cook";
  for(let i=0;i<70;i++)expect(pour.observe(1/30,batch.lots.produce.kg,role,wrong,null).receivedKg).toBe(0);
  expect(pour.plan(role).phase).toBe("approach");
  const prepared=new KitchenMealService(stations,lab,"human","minestrone","pass");
  props.reset();props.update(prepared);
  const carrier=props.cargo.get("produce")!;
  expect(carrier.visible).toBe(true);expect(pour.onTray).toBe(0);
  expect(prepared.lots.produce).toMatchObject({at:"dish-return",kg:0,holder:null});
  const world=new SpatialContactWorld({skin_m:.0015});
  world.addFixturesFromGltf(await read("assets/commissary_catering_3200.glb"));
  world.registerAgent(vesselAgentDef("carrier",[0,0,0],visibleSolids(carrier)));
  const support=world.restingSupport("carrier",kitchenLocalPoseFromThreeMatrix(carrier.matrixWorld),"fx_dish_soiled_table",.0001,.88);
  expect(support?.normal[2]).toBeGreaterThan(.99);
  expect(visibleSolids(carrier).length).toBeGreaterThan(12);
});

test("the held GN stops the recorded P50 forearm before it enters the steel rim", async () => {
  const worker = "chef-prep", cargo = "produce", link = "forearm_R";
  const props = await ready(), batch = new KitchenMealService(stations, lab, "human");
  batch.completed.add("knife");
  props.update(batch);
  const rim = visibleSolids(props.cargo.get(cargo)!)[4]!;
  const manifest = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json());
  const crew = new KitchenStaffCrew(manifest), at = {x: 0, y: 0, yaw: 0};
  crew.dispatch({staff_id: worker, preset: "p50", at, goal: at, seq: 1, activity: "walk"});
  crew.step(1 / 30);
  const arm = staffAgentDef(worker, crew.frames()[0]!.volumes.filter(volume => volume.capsule_id === link));
  const capsule = arm.links[0]!.shapes[0]!, root = planarPose(0, 0, 0);
  // Accepted transforms at 436.0 and 436.8 s of the original loaded board-to-kettle turn.
  const from: RigidPose = {p: [2.027242774,13.384200205,1.092816336], q: [-.500575402,-.277208892,-.000157858,.820109427]};
  const to: RigidPose = {p: [2.345451253,12.840649231,1.102863221], q: [-.175253509,.501576112,-.009135966,.847126995]};
  const panFrom: RigidPose = {p: [1.754110565,13.536392846,1.054329736], q: [-.000509100,.000470830,.705390667,.708818401]};
  const panTo: RigidPose = {p: [2.502404109,13.072843073,1.085437212], q: [-.000030772,.000692760,.002931432,.999995463]};
  expect(solidGap(capsule, from, rim, panFrom).gap).toBeCloseTo(.02424014, 6);
  expect(solidGap(capsule, to, rim, panTo).gap).toBeCloseTo(-.001974976, 6);
  for (const acknowledgeHolder of [false, true]) {
    const contacts = new ServiceContacts(new Group()), world = contacts.world;
    world.registerAgent(arm);
    world.registerAgent(vesselAgentDef(cargo, [0,0,0], [rim]));
    world.setAgentPose(worker, root, {[link]: from});
    world.setAgentPose(cargo, panFrom);
    world.attachVessel(cargo, worker);
    contacts.grasp.update(new Map([[worker, cargo]]), new Map([[cargo, acknowledgeHolder ? worker : null]]), new KitchenCadFleet());
    const step = world.resolve([{id: worker, root: {from: root, to: root}, links: {[link]: {from, to}},
      carried: {[cargo]: {from: panFrom, to: panTo}}}]).agents.get(worker)!;
    const gap = solidGap(capsule, step.links[link]!, rim, step.carried[cargo]!).gap;
    if (acknowledgeHolder) {
      expect(step.contacts.some(c => c.a.agent === cargo && c.b.link === link)).toBe(true);
      expect(step.fraction).toBeGreaterThan(0);
      expect(step.fraction).toBeLessThan(1);
      expect(gap).toBeGreaterThan(0);
    } else {
      expect(step.fraction).toBe(1);
      expect(gap).toBeLessThan(-.001);
    }
  }
});

test("the GN base blocks the recorded 32 Hz step through the P50 upper chest", async () => {
  const cook = "chef-prep", tray = "produce", link = "torso_upper";
  const props = await ready(), batch = new KitchenMealService(stations, lab, "human");
  batch.completed.add("knife");
  props.update(batch);
  const base = visibleSolids(props.cargo.get(tray)!)[0]!;
  const manifest = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json());
  const crew = new KitchenStaffCrew(manifest), origin = {x: 0, y: 0, yaw: 0};
  crew.dispatch({staff_id: cook, preset: "p50", at: origin, goal: origin, seq: 1, activity: "walk"});
  crew.step(1 / 32);
  const body = staffAgentDef(cook, crew.frames()[0]!.volumes.filter(v => v.capsule_id === link));
  const capsule = body.links[0]!.shapes[0]!;
  // Accepted and requested endpoints from the blocked board-to-kettle turn.
  const q: RigidPose["q"] = [-.003251468230735,-.000421974935968,-.022604086235756,.999739118558909];
  const from: RigidPose = {p: [13.140612058208124,8.23335047608693,1.091265030484504], q};
  const to: RigidPose = {p: [13.166178284161822,8.232163829742426,1.091265030484504], q};
  const root = planarPose(12.795685676920536,8.161800182356343,-.046381320);
  const rootTo = planarPose(12.821251902874234,8.160613536011840,-.046381320);
  const chest = planarPose(12.843440840902025,8.159583645161046,0,1.2258695644219233);
  const chestTo = planarPose(12.879044969819812,8.157931093489712,0,1.2159217785739584);
  const initial = solidGap(base, from, capsule, chest).gap;
  expect(initial).toBeCloseTo(.000521383446, 7);
  expect(solidGap(base, to, capsule, chestTo).gap).toBeCloseTo(-.009527319279, 7);

  const contacts = new ServiceContacts(new Group()), world = contacts.world;
  world.registerAgent(body);
  world.registerAgent(vesselAgentDef(tray, [0,0,0], [base]));
  world.setAgentPose(cook, root, {[link]: chest});
  world.setAgentPose(tray, from);
  world.attachVessel(tray, cook);
  contacts.grasp.update(new Map([[cook, tray]]), new Map([[tray, cook]]), new KitchenCadFleet());
  const result = world.resolve([{id: cook, root: {from: root, to: rootTo},
    links: {[link]: {from: chest, to: chestTo}}, carried: {[tray]: {from, to}}}]).agents.get(cook)!;
  expect(result.fraction).toBe(0);
  expect(result.contacts.some(c => c.a.agent === tray && c.b.link === link)).toBe(true);
  expect(solidGap(base, result.carried[tray]!, capsule, result.links[link]!).gap).toBeCloseTo(initial, 9);
});

test("the P50 pinches the formed cook grip with the first thumb joint clear of the weld during the dirty-table return", async () => {
  const props = await ready(), batch = new KitchenMealService(stations,lab,"human");
  batch.completed.add("knife");
  props.update(batch);
  const tray = props.cargo.get("produce")!, worker = "chef-prep", cad = new KitchenCadFleet();
  const bones = handModel("p50").bones.filter(b => b.name.endsWith("_R"));
  // The real unmodified hand at 587.5333 s in the GN's accepted local frame.
  const wrist: RigidPose = {p:[-.071087934,-.233810244,.103662602],q:[-.650158007,-.393548453,.506282345,.407544316]};
  const poses: Record<string,RigidPose> = {};
  for (const b of bones) {
    poses[b.name] = b.name === "hand_R" ? wrist : composePose(poses[b.parent]!,{p:b.origin,q:b.angles.tool!});
  }
  const contacts = new ServiceContacts(new Group()), root = planarPose(0,0,0);
  contacts.world.registerAgent({id:worker,kind:"human",links:bones.map(b=>({id:b.name,shapes:[{kind:"hull",points:b.vertices}]}))});
  contacts.world.registerAgent(vesselAgentDef("produce",[0,0,0],visibleSolids(tray)));
  contacts.world.setAgentPose(worker,root,poses);
  contacts.world.setAgentPose("produce",root);
  contacts.grasp.measure("produce",tray);
  contacts.grasp.update(new Map([[worker,"produce"]]), new Map([["produce",worker]]),cad);
  expect(contacts.grasp.handleOf("produce","staff")).toHaveLength(1);
  expect(contacts.grasp.handleOf("produce","staff")).not.toEqual(contacts.grasp.handleOf("produce","optimus"));
  const pinch = contacts.grasp.pinchWitnesses(worker,"produce",cad,0);
  expect(pinch).not.toBeNull();
  for (const skin of [pinch!.thumb,pinch!.index]) {
    expect(skin.gap_m).toBeLessThan(-.0001);
    expect(skin.gap_m).toBeGreaterThan(-contacts.grasp.give);
  }
  expect(contacts.grasp.observe().every(c=>c.kind==="pad-on-handle")).toBe(true);

  // The former welded frame held a 24 mm rod across this finger pocket. Rebuild
  // its actual rod and negative-X strut at the outboard rim and keep the recorded failure.
  const old = new Group(), head = new Mesh(new CylinderGeometry(.012,.012,.104,14));
  head.position.set(.027,.154,.2085);head.rotation.z=Math.PI/2;old.add(head);
  const upper=new Vector3(-.017,.154,.2085), lower=new Vector3(-.017,.037,.1585);
  const axis=upper.clone().sub(lower), post=new Mesh(new CylinderGeometry(.007,.007,axis.length(),12));
  post.position.copy(lower).lerp(upper,.5);post.quaternion.setFromUnitVectors(new Vector3(0,1,0),axis.normalize());old.add(post);
  const [bar,weld]=visibleSolids(old), gaps=(id:string,shape:typeof bar)=>solidGap(
    {kind:"hull",points:bones.find(b=>b.name===id)!.vertices},poses[id]!,shape!,root).gap;
  expect(gaps("thumb_02_R",bar)).toBeCloseTo(-.02077976,6);
  expect(gaps("thumb_01_R",weld)).toBeCloseTo(-.01270588,6);
});

test.each(["loaded pinch", "recorded empty-hand reach"] as const)("the P50 raises the GN at the range with the %s", async mode => {
  const props = await ready(), batch = new KitchenMealService(stations,lab,"human"), worker = "chef-prep";
  batch.completed.add("knife");
  props.update(batch);
  batch.lots.produce.holder = worker;
  const crew = new KitchenStaffCrew(parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json()));
  const fleet = new CommissaryFleetController(undefined,"service"), cad = new KitchenCadFleet();
  fleet.startServiceShift("human");
  const contacts = new ServiceContacts(await read("assets/commissary_catering_3200.glb")), packet = fleet.snapshot();
  // Accepted P50 stance and tray orientation on the storage-start approach to the soup pot.
  const at = {x:13.778188447046194,y:8.144548732966765,yaw:0.0007592257924520229}, dt = 1/30;
  const tray = props.cargo.get("produce")!, q:RigidPose["q"] = [.000125445220263,.000625898989236,-.000000078618604,.999999796256952];
  const base = {staff_id:worker,preset:"p50" as const,at,goal:at,activity:"carry" as const,carry_hand:"right" as const};
  crew.dispatch({...base,seq:1});
  for(let i=0;i<50;i++)crew.step(dt);
  const prior = crew.frames()[0]!, pinch = prior.sockets.pinch_grip_R;
  props.accept("produce",{p:[0,0,0],q});
  const grip = props.cargoGripWorld("produce",new Vector3(),"cook")!;
  const pose:RigidPose = {q,p:[pinch[0]-grip.x,pinch[1]+grip.z,pinch[2]-grip.y]};
  props.accept("produce",pose);
  const actual = props.loadFor(batch,worker)!, footprint = solidsFootprint(visibleSolids(tray).map(shape=>({shape,pose})));
  const hold = sideGripCarry(prior,footprint,[actual.centre.x,-actual.centre.z,actual.centre.y]);
  const load = {id:"produce",mass_kg:actual.kg,size_m:actual.size_m!,side_grip:hold};
  expect(hold.pinch_ahead_m).toBeGreaterThan(.35);
  expect(actual.kg).toBeGreaterThan(3);
  const advance=()=>{
    const staff=crew.propose(dt);
    contacts.resolve(cad,packet,packet,staff,()=>{},props.physical(batch,staff),new Map([[worker,"produce"]]),dt,[]);
    const step=contacts.last!.agents.get(worker)!;
    crew.commitFraction(worker,step.fraction);
    if(step.carried.produce)props.accept("produce",step.carried.produce);
    return step;
  };
  crew.dispatch({...base,load,seq:2});
  for(let i=0;i<60;i++)expect(advance().fraction).toBe(1);
  const plan=props.vegetablePour.plan("cook"), approachX=13.801999998704225;
  const work={x:approachX+(mode==="loaded pinch"?hold.pinch_ahead_m:.20),y:-plan.target.z,z:plan.target.y+.012};
  crew.dispatch({staff_id:worker,goal:at,gesture:"touch",activity:"prep",load,seq:3,work_point:work});
  let blocked=false, error=Infinity, minTorso=.2;
  for(let i=0;i<100;i++){
    const step=advance(),hand=crew.frames()[0]!.sockets.pinch_grip_R;
    error=Math.hypot(hand[0]-work.x,hand[1]-work.y,hand[2]-work.z);
    for(const g of contacts.world.gapsBetween({agent:"produce"},{agent:worker,link:"torso_upper"},.2))minTorso=Math.min(minTorso,g.gap_m);
    if(step.fraction===0&&step.contacts.some(g=>g.a.agent==="produce"&&g.a.shape===0&&g.b.link==="torso_upper")){blocked=true;break;}
    if(error<.004)break;
  }
  if(mode==="recorded empty-hand reach"){
    expect(blocked).toBe(true);expect(error).toBeGreaterThan(.05);
    expect(minTorso).toBeGreaterThanOrEqual(-1e-6);expect(minTorso).toBeLessThan(.002);
  }else{
    expect(blocked).toBe(false);expect(error).toBeLessThan(.004);
    expect(minTorso).toBeGreaterThan(.02);
  }
},20000);

test.each([0.012, 0.024])("a P50 carries the pinched GN through a traffic hold and turn with %f m less room", async setback => {
  const props = await ready(), worker = "chef-prep";
  const batch = new KitchenMealService(stations, lab, "human");
  batch.completed.add("knife");
  props.update(batch);
  batch.lots.produce.holder = worker;
  const crew = new KitchenStaffCrew(parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json()));
  const fleet = new CommissaryFleetController(undefined, "service"), cad = new KitchenCadFleet();
  const contacts = new ServiceContacts(await read("assets/commissary_catering_3200.glb")), packet = fleet.snapshot();
  // Start from the mid-aisle chassis and bin attitude observed at the interrupted board-to-kettle turn.
  // The two starting grips place the near rim another 12 mm and 24 mm toward the torso.
  const at = {x: 11.671436379314509, y: 11.414024666151448, yaw: -0.5400385161605412};
  const pose: RigidPose = {
    p: [12.002669176967427 - setback * Math.cos(at.yaw), 11.318709887358649 - setback * Math.sin(at.yaw), 1.0927291804197699],
    q: [0.00029030085430189925, 0.0005356991961798959, -0.2670543281626128, 0.9636812826663185],
  };
  props.accept("produce", pose);
  const grip = props.cargoGripWorld("produce", new Vector3(), "cook")!;
  const dt = 1 / 30;
  crew.dispatch({staff_id: worker, preset: "p50", at, goal: at, seq: 1, activity: "prep", gesture: "touch",
    work_point: {x: grip.x, y: -grip.z, z: grip.y}});
  for (let tick = 0; tick < 70; tick++) crew.step(dt);
  const prior = crew.frames()[0]!, [x, y, z] = prior.sockets.pinch_grip_R;
  expect(grip.distanceTo(new Vector3(x, z, -y))).toBeLessThan(.002);
  const actual = props.loadFor(batch, worker)!, tray = props.cargo.get("produce")!;
  const footprint = solidsFootprint(visibleSolids(tray).map(shape => ({shape, pose})));
  const hold = sideGripCarry(prior, footprint, [actual.centre.x, -actual.centre.z, actual.centre.y]);
  const load = {id: "produce", mass_kg: actual.kg, size_m: actual.size_m!, side_grip: hold};
  const carry = {staff_id: worker, activity: "carry" as const, carry_hand: "right" as const, load};
  const step = () => {
    const staff = crew.propose(dt);
    contacts.resolve(cad, packet, packet, staff, () => {}, props.physical(batch, staff), new Map([[worker, "produce"]]), dt, []);
    const accepted = contacts.last!.agents.get(worker)!;
    crew.commitFraction(worker, accepted.fraction);
    if (accepted.carried.produce) props.accept("produce", accepted.carried.produce);
    return accepted;
  };
  crew.dispatch({...carry, seq: 2, keep_grip: true, walk_facing_rad: at.yaw, goal: at});
  for (let tick = 0; tick < 50; tick++) expect(step().fraction).toBe(1);
  const goal = {x: at.x + .24, y: at.y + .16};
  crew.dispatch({...carry, seq: 3, goal});
  let minChestGap = Infinity;
  for (let tick = 0; tick < 100; tick++) {
    expect(step().fraction).toBe(1);
    for (const c of contacts.world.gapsBetween({agent: "produce"}, {agent: worker, link: "torso_upper"}, .20)) {
      minChestGap = Math.min(minChestGap, c.gap_m);
    }
  }
  expect(Number.isFinite(minChestGap)).toBe(true);
  expect(minChestGap).toBeGreaterThan(contacts.world.skin);
  const end = crew.frames()[0]!.root;
  expect(Math.hypot(end.x - goal.x, end.y - goal.y)).toBeLessThan(.06);
}, 25000);

test.each(["working stance", "crowded stance", "recorded crowded stance"] as const)("the original staff rig tips the raised bail from the %s",async stance=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human"),role="cook",worker="chef-prep";
  const rig=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
  const crew=new KitchenStaffCrew(rig),cad=new KitchenCadFleet(),fleet=new CommissaryFleetController(undefined,"service");
  fleet.startServiceShift("human");const packet=fleet.snapshot();
  const contacts=new ServiceContacts(await read("assets/commissary_catering_3200.glb"));
  batch.completed.add("knife");props.update(batch);
  const pour=props.vegetablePour,dt=1/30,originalKg=batch.lots.produce.kg,tray=props.cargo.get("produce")!;
  if (stance === "recorded crowded stance") {
    // The earlier P50 left-hand hit was recorded with a straight, rim-mounted bail.
    // Refit exactly that bar and its vertical welds for the historical control.
    const bar = tray.getObjectByName("cook bail") as Mesh;
    bar.geometry = new CylinderGeometry(.012,.012,.104,14);
    bar.rotation.set(0,0,Math.PI/2); bar.position.z = .1585;
    tray.getObjectByName("meal_grip_cook")!.position.copy(bar.position);
    const welds = tray.children.filter((node): node is Mesh => node instanceof Mesh && node.name === "welded bail support");
    expect(welds).toHaveLength(2);
    for (const [i,leg] of welds.entries()) {
      leg.geometry = new CylinderGeometry(.007,.007,.154-.037,12);
      leg.position.set(.027+(i===0?-.044:.044),(.154+.037)/2,.1585);
      leg.quaternion.identity();
    }
    tray.updateWorldMatrix(true, true);
  }
  // The transfer begins with a cook already carrying diced vegetables. Board pickup and transport
  // belong to the storage-start replay. This initial condition fits the real bail to the live palm.
  const parked=pour.parkedPose();props.accept("produce",parked);
  const seat=pour.plan(role).stancePoint;
  const offset=stance==="working stance"?VEGETABLE_POUR_COOK_STANCE:{reachM:0.295,shoulderM:-0.115};
  const goal={x:seat.x-offset.reachM,y:-seat.z-offset.shoulderM,yaw:stations.soup.yaw};
  crew.dispatch({staff_id:worker,preset:"p50",seq:1,at:goal,goal,activity:"prep",gesture:"touch",free_hand:"tuck",
    work_point:{x:seat.x-0.14,y:-seat.z,z:seat.y+0.075}});
  for(let i=0;i<60;i++)crew.step(dt);
  const initial=crew.frames()[0]!.sockets.pinch_grip_R,rawGrip=props.cargoGripWorld("produce",new Vector3(),role)!;
  const shift=new Vector3(initial[0],initial[2],-initial[1]).sub(rawGrip);
  props.accept("produce",{q:parked.q,p:[parked.p[0]+shift.x,parked.p[1]-shift.z,parked.p[2]+shift.y]});
  batch.lots.produce.holder=worker;
  const makeWrench=(override?:Partial<GraspCapacityLimits>):PourWrenchContext=>{
    const f=crew.frames()[0]!;
    const lp=f.sockets.pinch_grip_L;
    return {
      dynamics:props.produceDynamicsLocal(originalKg,true),
      padContacts:contacts.grasp.staffPadContacts(worker,"produce",0.004),
      wrists:{R:f.bones.hand_R?.head,L:f.bones.hand_L?.head},
      warmStart:true,
      leftPinchWorld:new Vector3(lp[0],lp[2],-lp[1]),
      ...(override?{capacity:override}:{}),
    };
  };
  let last="",seq=1,summary="",entered=0,complete=false,rackHit=false,lastTransfer:ReturnType<typeof pour.observe>|undefined;
  for(let i=0;i<1250;i++){
    const plan=pour.plan(role),k=plan.key,point=plan.target;
    if(last!==k){
      crew.dispatch({staff_id:worker,preset:"p50",seq:++seq,goal,activity:"prep",
        gesture:"touch",free_hand:plan.leftTarget?undefined:"tuck",
        work_point:{x:point.x,y:-point.z,z:point.y},
        left_work_point:plan.leftTarget?{x:plan.leftTarget.x,y:-plan.leftTarget.z,z:plan.leftTarget.y}:undefined,
        left_pinch:plan.leftPinch});
      last=k;
    }
    const staff=crew.propose(dt),physical=props.physical(batch,staff),cargo=physical.find(item=>item.id==="produce")!;
    const from=staff[0]!.sockets_from.pinch_grip_R,to=staff[0]!.sockets_to.pinch_grip_R;
    const wrench=stance==="working stance"?makeWrench():undefined;
    const contact={world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,wrench};
    cargo.motion=pour.motion({from:planarPose(from[0],from[1],0,from[2]),to:planarPose(to[0],to[1],0,to[2])},role,dt,worker,contact)??undefined;
    contacts.resolve(cad,packet,packet,staff,()=>{},physical,new Map([[worker,"produce"]]),dt,[]);
    const a=contacts.last!.agents.get(worker)!;
    const rackLink = stance === "recorded crowded stance" ? "hand_L" : "forearm_L";
    if (a.fraction === 0 && a.contacts.some(c => c.a.link === rackLink && c.b.fixture === "vessel:soup-tipping-rest" &&
      (stance === "recorded crowded stance" || c.b.shape === 4))) {
      rackHit = true;
      if (stance !== "working stance") break;
    }
    if(a.carried.produce)props.accept("produce",a.carried.produce);
    crew.commitFraction(worker,a.fraction);
    const raw=crew.frames()[0]!.sockets.pinch_grip_R,pinch=new Vector3(raw[0],raw[2],-raw[1]);
    const grip=props.cargoGripWorld("produce",new Vector3(),role)!;
    const r=pour.observe(dt,originalKg,role,pinch,{world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,
      wrench:stance==="working stance"?makeWrench():undefined});
    lastTransfer=r;
    entered+=r.enteredKg;
    if(r.complete&&contacts.world.restingSupport("produce",kitchenLocalPoseFromThreeMatrix(tray.matrixWorld),"vessel:soup-tipping-rest",0.002,0.88)){complete=true;break;}
    summary=JSON.stringify({step:k,entered,offset:pinch.distanceTo(point),toGrip:pinch.distanceTo(grip),
      point:point.toArray(),pinch:pinch.toArray(),fraction:a.fraction,hit:a.contacts[0],wrench:r.wrench?.reason});
  }
  if(stance!=="working stance"){expect(rackHit,summary).toBe(true);expect(complete).toBe(false);expect(entered).toBe(0);return;}
  expect(complete,summary).toBe(true);expect(entered).toBeCloseTo(originalKg,9);
  expect(contacts.last!.stats.staticSolids).toBeGreaterThan(1000);
  const w=lastTransfer?.wrench;
  expect(w).toBeDefined();
  expect(w!.warmStart).toBe(true);
  expect(w!.feasible).toBe(true);
  expect(w!.mode).toBe("two-hand");
  expect(w!.refusedSteps).toBe(1);
  expect(w!.slippedSteps).toBe(0);
  expect(w!.twoHandSteps).toBeGreaterThan(50);
  expect(w!.peakPinchRN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxPinchN);
  expect(w!.peakPinchLN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxPinchN);
  expect(w!.peakWristRNm).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxWristTorqueNm);
  expect(w!.peakWristLNm).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxWristTorqueNm);
  expect(w!.minRollerNormalN).toBeGreaterThanOrEqual(0);
  expect(w!.peakForceResidualN).toBeLessThan(1e-9);
  expect(w!.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(w!.capacity.calibration).toBe("modeled");
},20000);

test("P50 tick-8 frictionless benchmark, 48-ray squeeze bounds, and finite soft-contact torsion limits (frob-de1sr)",()=>{
  // Exact tick-8 measured geometry from frob-kitchen-cook-grip-wrench-de1sr (kitchen axes, z up).
  const massKg=3.250219755,g=9.80665;
  const com:[number,number,number]=[14.390499,8.185813,1.303462];
  const idx:[number,number,number]=[14.412103,7.980421,1.409377];
  const thm:[number,number,number]=[14.398858,7.987836,1.415985];
  const H:[number,number,number]=[0.5*(idx[0]+thm[0]),0.5*(idx[1]+thm[1]),0.5*(idx[2]+thm[2])];
  const r1:[number,number,number]=[14.452204,8.222000,1.255998];
  const r2:[number,number,number]=[14.452204,8.164000,1.255998];
  const nR:[number,number,number]=[0.022697,0,0.999742];
  const dyn={massKg,comKitchen:com,inertiaWorld:[0.05,0,0,0.05,0,0.05] as [number,number,number,number,number,number],
    linearAccelKitchen:[0,0,0] as [number,number,number],angularVelKitchen:[0,0,0] as [number,number,number],angularAccelKitchen:[0,0,0] as [number,number,number],gravityMps2:g};
  const couple=solveMinimumFreeCouple(dyn,H,[r1,r2],nR);
  expect(couple.freeCoupleNm).toBeCloseTo(1.80191,4);
  expect(couple.rollerTotalN).toBeCloseTo(25.45687,4);
  expect(couple.handForceN[0]).toBeCloseTo(-0.57780,4);
  expect(couple.handForceN[1]).toBeCloseTo(0,4);
  expect(couple.handForceN[2]).toBeCloseTo(6.42346,4);
  expect(couple.freeCoupleVecNm[0]).toBeCloseTo(0.37455,4);
  expect(couple.freeCoupleVecNm[1]).toBeCloseTo(1.75718,4);
  expect(couple.freeCoupleVecNm[2]).toBeCloseTo(0.13744,4);
  expect(couple.rollerNormalN[0]!).toBeGreaterThanOrEqual(0);
  expect(couple.rollerNormalN[1]!).toBeGreaterThanOrEqual(0);

  // Two-point Coulomb model with padMu=0.6, rollerMu=0, zero pad spin, 48-ray inner/outer brackets.
  const pads:WrenchPadContact[]=[
    {hand:"R",link:"index_03_R",point:idx,normalIntoTray:[-0.854455,0.417594,0.309066],gapM:-0.000236},
    {hand:"R",link:"thumb_03_R",point:thm,normalIntoTray:[0.805497,-0.338137,-0.486659],gapM:-0.001352},
  ];
  const rollers=[
    {point:r1,normalIntoTray:nR,gapM:0.001177},
    {point:r2,normalIntoTray:nR,gapM:0.001177},
  ];
  const inner=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,padContacts:pads,wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
    capacity:{padMu:0.6,rollerMu:0,maxPinchN:1e6,maxHandForceN:1e6,maxWristTorqueNm:1e6,torsionalCoeff:0,coneRays:48,outerCone:false},
  });
  const outer=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,padContacts:pads,wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
    capacity:{padMu:0.6,rollerMu:0,maxPinchN:1e6,maxHandForceN:1e6,maxWristTorqueNm:1e6,torsionalCoeff:0,coneRays:48,outerCone:true},
  });
  expect(inner.feasible).toBe(true);
  expect(outer.feasible).toBe(true);
  expect(outer.hands.R.summedPinchN).toBeLessThanOrEqual(inner.hands.R.summedPinchN);
  expect(outer.hands.R.summedPinchN).toBeCloseTo(521.005,1);
  expect(inner.hands.R.summedPinchN).toBeCloseTo(522.329,1);
  expect(inner.forceResidualN).toBeLessThan(1e-9);
  expect(inner.momentResidualNm).toBeLessThan(1e-9);
  expect(inner.hands.R.spinTorqueSumNm).toBe(0);

  // Under modeled P50 capacity, single-hand lift is genuinely refused (never a fictional hinge).
  const singleModeled=solveGraspWrench({dynamics:dyn,rollerSupports:rollers,padContacts:pads,wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]}});
  expect(singleModeled.feasible).toBe(false);
  expect(singleModeled.reason).toBe("pinch-exceeded");
  expect(singleModeled.capacity.calibration).toBe("modeled");

  // Finite soft-contact torsional capacity stays strictly bounded and still cannot rescue single-hand P50 lift.
  const softBounded=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,padContacts:pads,wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
    capacity:{torsionalCoeff:0.25,patchRadiusM:0.005},
  });
  expect(softBounded.feasible).toBe(false);
  expect(softBounded.reason).toBe("pinch-exceeded");
  const softRelaxed=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,padContacts:pads,wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
    capacity:{maxPinchN:1e6,maxHandForceN:1e6,maxWristTorqueNm:1e6,torsionalCoeff:0.25,patchRadiusM:0.005,coneRays:48},
  });
  expect(softRelaxed.feasible).toBe(true);
  expect(softRelaxed.hands.R.spinTorqueSumNm).toBeLessThanOrEqual(
    0.25*DEFAULT_P50_GRASP_CAPACITY.padMu*0.005*softRelaxed.hands.R.summedPinchN+1e-9,
  );
  // Explicit separated-pad and past-give refusal checks.
  const separated=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,
    padContacts:pads.map(p=>({...p,gapM:0.004})),
    wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
  });
  expect(separated.feasible).toBe(false);
  expect(separated.reason).toBe("separated-pads");
  expect(separated.hands.R.activeContacts).toBe(0);
  const pastGive=solveGraspWrench({
    dynamics:dyn,rollerSupports:rollers,
    padContacts:pads.map(p=>({...p,gapM:-0.003})),
    wrists:{R:[H[0]-0.08,H[1],H[2]-0.05]},
  });
  expect(pastGive.feasible).toBe(false);
  expect(pastGive.reason).toBe("past-give");
});

test("a carried tray's equilibrium closes to rounding, not to the nanonewton a long solve collects",()=>{
  // One step of the G1's two-hand tray carry at 32 Hz (seed 9). The tableau's own rounding left 1.15 nN of its 33 N
  // unbalanced, more than the shift's audit accepts of a balanced load.
  const padContacts:WrenchPadContact[]=[
    {hand:"R",link:"index_02_R",point:[9.753040685639395,12.870086061291572,1.1532512012926752],normalIntoTray:[-0.55824720694853,0.534492717885653,0.6345688224782028],gapM:-0.00021628610699302774},
    {hand:"R",link:"index_03_R",point:[9.751156964153287,12.870942295046078,1.1524541706142943],normalIntoTray:[-0.3445413657056973,0.4442435863563526,0.8270059753707338],gapM:-0.0014425513173258301},
    {hand:"R",link:"thumb_02_R",point:[9.74453554678852,12.878478697716787,1.1648479041758257],normalIntoTray:[0.43052053620772385,-0.4661386899439909,-0.7728950702655011],gapM:-0.0014122212072315444},
    {hand:"R",link:"thumb_03_R",point:[9.745856706240884,12.87879136286103,1.1654049740106023],normalIntoTray:[0.3905966150130405,-0.5036884364502573,-0.7705402282338345],gapM:-0.001268715963625946},
    {hand:"L",link:"index_02_L",point:[9.731461677042411,13.291945003537815,1.1559983331950416],normalIntoTray:[-0.8395344285115223,-0.35366392634444405,0.4124363836356626],gapM:-0.00021204344197805385},
    {hand:"L",link:"index_03_L",point:[9.729058519423607,13.291251950841367,1.1535569459892554],normalIntoTray:[-0.6108154763269082,-0.47366798113200376,0.6344628417250802],gapM:-0.0013906493831546476},
    {hand:"L",link:"thumb_02_L",point:[9.718607930897608,13.284468232467697,1.1634105931423138],normalIntoTray:[0.7326281766173018,0.4918211876132062,-0.4704974752760561],gapM:-0.0014065214312113323},
    {hand:"L",link:"thumb_03_L",point:[9.719441648577362,13.28377061691322,1.1639350443167582],normalIntoTray:[0.6130805876631552,0.4754220344229061,-0.6309564820300885],gapM:-0.0012601741426793987},
  ];
  const carry=solveGraspWrench({
    dynamics:{massKg:3.3348235712155527,comKitchen:[9.73480658936224,13.080774174956794,1.0512839149356732],
      inertiaWorld:[0.027485183916850696,0.008963506275100806,0.030677684906055207,0.000496333892438756,-0.0006542074228080021,0.0010614714915638589],
      linearAccelKitchen:[7.275957614183426e-12,1.8189894035458565e-12,0],angularVelKitchen:[0,0,0],angularAccelKitchen:[0,0,0]},
    rollerSupports:[],rearPadSupports:[],padContacts,
    wrists:{R:[9.642060488995789,12.859182774059624,1.1242496720142874],L:[9.640011797471848,13.354909412637987,1.1252991427237575]},freeCarry:true,
  });
  expect(carry.feasible).toBe(true);
  expect(carry.mode).toBe("two-hand");
  expect(carry.forceResidualN).toBeLessThan(1e-12);
  expect(carry.momentResidualNm).toBeLessThan(1e-12);
});

test.each([30,32] as const)("P50 warm-start two-hand wrench-gated pour conserves mass with zero faults at %i Hz (frob-de1sr)",
  hz=>checkCookPour("p50",hz),25000);
test.each([30,32] as const)("P05 warm-start two-hand wrench-gated pour conserves mass with zero faults at %i Hz",
  hz=>checkCookPour("p05",hz),25000);
test("the P05 thumb stops the tray at the original P50 approach",
  ()=>checkCookPour("p05",30,true),25000);

async function checkCookPour(preset:"p05"|"p50",hz:number,originalApproach=false){
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human"),role="cook",worker="chef-prep";
  const rig=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
  const crew=new KitchenStaffCrew(rig),cad=new KitchenCadFleet(),fleet=new CommissaryFleetController(undefined,"service");
  fleet.startServiceShift("human");const packet=fleet.snapshot();
  const contacts=new ServiceContacts(await read("assets/commissary_catering_3200.glb"));
  batch.completed.add("knife");props.update(batch);
  const pour=props.vegetablePour,dt=1/hz,originalKg=batch.lots.produce.kg;
  // Verify full vs empty diced mass, bare tray mass, COM shift, and positive-definite inertia tensor.
  const fullDyn=props.produceDynamicsLocal(originalKg,true);
  const emptyDicedDyn=props.produceDynamicsLocal(0,true);
  const bareDyn=props.produceDynamicsLocal(0,false);
  expect(fullDyn.kg-emptyDicedDyn.kg).toBeCloseTo(originalKg,6);
  expect(emptyDicedDyn.kg-bareDyn.kg).toBeGreaterThan(1.0); // HDPE board + removable chute
  expect(fullDyn.inertiaLocal[0]).toBeGreaterThan(emptyDicedDyn.inertiaLocal[0]);
  expect(fullDyn.inertiaLocal[1]).toBeGreaterThan(emptyDicedDyn.inertiaLocal[1]);
  expect(fullDyn.inertiaLocal[2]).toBeGreaterThan(emptyDicedDyn.inertiaLocal[2]);

  const parked=pour.parkedPose();props.accept("produce",parked);
  const seat=pour.plan(role).stancePoint;
  // The storage run stops walking just inside the 25 mm dock tolerance.
  const stance=originalApproach?VEGETABLE_POUR_COOK_STANCE:vegetablePourStance(preset);
  const goal={x:seat.x-stance.reachM,y:-seat.z-stance.shoulderM,yaw:stations.soup.yaw};
  const at=originalApproach?{...goal,x:goal.x-.0249}:goal;
  crew.dispatch({staff_id:worker,preset,seq:1,at,goal,activity:"prep",gesture:"touch",free_hand:"tuck",
    work_point:{x:seat.x-0.14,y:-seat.z,z:seat.y+0.075}});
  for(let i=0;i<2*hz;i++)crew.step(dt);
  const initial=crew.frames()[0]!.sockets.pinch_grip_R,rawGrip=props.cargoGripWorld("produce",new Vector3(),role)!;
  const shift=new Vector3(initial[0],initial[2],-initial[1]).sub(rawGrip);
  props.accept("produce",{q:parked.q,p:[parked.p[0]+shift.x,parked.p[1]-shift.z,parked.p[2]+shift.y]});
  batch.lots.produce.holder=worker;

  const makeWrench=():PourWrenchContext=>{
    const f=crew.frames()[0]!;const lp=f.sockets.pinch_grip_L;
    return {dynamics:props.produceDynamicsLocal(originalKg,true),padContacts:contacts.grasp.staffPadContacts(worker,"produce",0.004),
      wrists:{R:f.bones.hand_R?.head,L:f.bones.hand_L?.head},warmStart:true,leftPinchWorld:new Vector3(lp[0],lp[2],-lp[1])};
  };
  let last="",seq=1,entered=0,spilled=0,complete=false,penetrationCount=0,audit:ReturnType<typeof pour.observe>["wrench"];
  let thumbStopped=false;
  for(let i=0;i<15*hz;i++){
    const plan=pour.plan(role),k=plan.key,point=plan.target;
    if(last!==k){
      crew.dispatch({staff_id:worker,preset,seq:++seq,goal,activity:"prep",gesture:"touch",
        free_hand:plan.leftTarget?undefined:"tuck",
        work_point:{x:point.x,y:-point.z,z:point.y},
        left_work_point:plan.leftTarget?{x:plan.leftTarget.x,y:-plan.leftTarget.z,z:plan.leftTarget.y}:undefined,
        left_pinch:plan.leftPinch});
      last=k;
    }
    const staff=crew.propose(dt);
    const contact={world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,wrench:makeWrench()};
    contacts.resolve(cad,packet,packet,staff,()=>{},props.physical(batch,staff),new Map([[worker,"produce"]]),dt,[],
      (id,holder,grip,fraction)=>id==="produce"?pour.motion(grip,role,dt*fraction,holder,contact):null,
      {pose:(id,fraction)=>crew.previewFraction(id,fraction),physical:people=>props.physical(batch,people)});
    const a=contacts.last!.agents.get(worker)!;
    for(const c of a.contacts)if(c.gap_m<0&&!c.compliant)penetrationCount++;
    if(a.fraction===0&&a.contacts.some(c=>c.a.agent==="produce"&&c.b.link==="thumb_03_R"))thumbStopped=true;
    if(a.carried.produce)props.accept("produce",a.carried.produce);
    crew.commitFraction(worker,a.fraction);
    const raw=crew.frames()[0]!.sockets.pinch_grip_R,pinch=new Vector3(raw[0],raw[2],-raw[1]);
    const r=pour.observe(dt,originalKg,role,pinch,{world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,wrench:makeWrench()});
    entered+=r.enteredKg;spilled+=r.spilledKg;audit=r.wrench;
    if(r.complete){complete=true;break;}
  }
  expect(penetrationCount).toBe(0);
  expect(contacts.grasp.faults()).toHaveLength(0);
  expect(spilled).toBe(0);
  if(originalApproach){
    expect(thumbStopped).toBe(true);
    expect(pour.plan(role).phase).toBe("approach");
    expect(complete).toBe(false);
    expect(entered).toBe(0);
    return;
  }
  expect(complete).toBe(true);
  expect(entered).toBeCloseTo(originalKg,9);
  expect(audit).toBeDefined();
  expect(audit!.warmStart).toBe(true);
  expect(audit!.feasible).toBe(true);
  expect(audit!.mode).toBe("two-hand");
  expect(vegetableGripReading(audit)).toBe(`Two hands · peak ${(100*audit!.maxSaturation).toFixed(1)}% of modeled limit`);
  expect(audit!.refusedSteps).toBe(1);
  expect(audit!.slippedSteps).toBe(0);
  expect(audit!.twoHandSteps).toBeGreaterThan(50);
  expect(audit!.minRollerNormalN).toBeGreaterThanOrEqual(0);
  expect(audit!.peakPinchRN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxPinchN);
  expect(audit!.peakPinchLN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxPinchN);
  expect(audit!.peakWristRNm).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxWristTorqueNm);
  expect(audit!.peakWristLNm).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxWristTorqueNm);
  expect(audit!.peakHandForceRN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxHandForceN);
  expect(audit!.peakHandForceLN).toBeLessThanOrEqual(DEFAULT_P50_GRASP_CAPACITY.maxHandForceN);
  expect(audit!.peakForceResidualN).toBeLessThan(1e-9);
  expect(audit!.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(audit!.maxSaturation).toBeLessThan(1);
}

test.each([
  "reduced-friction",
  "reduced-pinch",
  "reduced-wrist-torque",
  "removed-left-contact",
  "overload-and-com-shift",
  "separated-pads",
  "mid-pour-grip-loss-slips",
] as const)("wrench negative control (%s) stops or slips instead of retaining a fictional hinge (frob-de1sr)",async mode=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human"),role="cook",worker="chef-prep";
  const rig=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
  const crew=new KitchenStaffCrew(rig),cad=new KitchenCadFleet(),fleet=new CommissaryFleetController(undefined,"service");
  fleet.startServiceShift("human");const packet=fleet.snapshot();
  const contacts=new ServiceContacts(await read("assets/commissary_catering_3200.glb"));
  batch.completed.add("knife");props.update(batch);
  const pour=props.vegetablePour,dt=1/30,originalKg=batch.lots.produce.kg,tray=props.cargo.get("produce")!;
  const parked=pour.parkedPose();props.accept("produce",parked);
  const seat=pour.plan(role).stancePoint;
  const goal={x:seat.x-VEGETABLE_POUR_COOK_STANCE.reachM,y:-seat.z-VEGETABLE_POUR_COOK_STANCE.shoulderM,yaw:stations.soup.yaw};
  crew.dispatch({staff_id:worker,preset:"p50",seq:1,at:goal,goal,activity:"prep",gesture:"touch",free_hand:"tuck",
    work_point:{x:seat.x-0.14,y:-seat.z,z:seat.y+0.075}});
  for(let i=0;i<60;i++)crew.step(dt);
  const initial=crew.frames()[0]!.sockets.pinch_grip_R,rawGrip=props.cargoGripWorld("produce",new Vector3(),role)!;
  const shift=new Vector3(initial[0],initial[2],-initial[1]).sub(rawGrip);
  props.accept("produce",{q:parked.q,p:[parked.p[0]+shift.x,parked.p[1]-shift.z,parked.p[2]+shift.y]});
  batch.lots.produce.holder=worker;

  let peakAngle=0,angleAfterFault=Infinity,faultTriggered=false;
  const makeWrench=(step:number):PourWrenchContext=>{
    const f=crew.frames()[0]!;const lp=f.sockets.pinch_grip_L;
    const dyn=props.produceDynamicsLocal(originalKg,true);
    let padContacts=contacts.grasp.staffPadContacts(worker,"produce",0.004);
    let capacity:Partial<GraspCapacityLimits>|undefined;
    if(mode==="reduced-friction")capacity={padMu:0.05};
    else if(mode==="reduced-pinch")capacity={maxPinchN:8};
    else if(mode==="reduced-wrist-torque")capacity={maxWristTorqueNm:0.20};
    else if(mode==="removed-left-contact")padContacts=padContacts.filter(p=>p.hand==="R");
    else if(mode==="overload-and-com-shift"){
      dyn.kg*=4.5;
      dyn.comLocalKitchen=[dyn.comLocalKitchen[0]-0.08,dyn.comLocalKitchen[1],dyn.comLocalKitchen[2]+0.06];
    }else if(mode==="separated-pads"){
      padContacts=padContacts.map(p=>({...p,gapM:0.004}));
    }else if(mode==="mid-pour-grip-loss-slips"&&faultTriggered){
      // Cut left hand contact & reduce pinch mid-tilt once lifted past 0.25 rad; must slip back toward rack.
      padContacts=padContacts.filter(p=>p.hand==="R");
      capacity={maxPinchN:15};
    }
    void step;
    return {dynamics:dyn,padContacts,wrists:{R:f.bones.hand_R?.head,L:f.bones.hand_L?.head},
      warmStart:true,leftPinchWorld:new Vector3(lp[0],lp[2],-lp[1]),...(capacity?{capacity}:{})};
  };

  let last="",seq=1,entered=0,complete=false,audit:ReturnType<typeof pour.observe>["wrench"];
  const reasons=new Set<string>();
  for(let i=0;i<160;i++){
    const plan=pour.plan(role),k=plan.key,point=plan.target;
    if(last!==k){
      crew.dispatch({staff_id:worker,preset:"p50",seq:++seq,goal,activity:"prep",gesture:"touch",
        free_hand:plan.leftTarget?undefined:"tuck",
        work_point:{x:point.x,y:-point.z,z:point.y},
        left_work_point:plan.leftTarget?{x:plan.leftTarget.x,y:-plan.leftTarget.z,z:plan.leftTarget.y}:undefined,
        left_pinch:plan.leftPinch});
      last=k;
    }
    const staff=crew.propose(dt),physical=props.physical(batch,staff),cargo=physical.find(item=>item.id==="produce")!;
    const from=staff[0]!.sockets_from.pinch_grip_R,to=staff[0]!.sockets_to.pinch_grip_R;
    const contact={world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,wrench:makeWrench(i)};
    cargo.motion=pour.motion({from:planarPose(from[0],from[1],0,from[2]),to:planarPose(to[0],to[1],0,to[2])},role,dt,worker,contact)??undefined;
    // Refit the articulated hand against a stationary knob on a shortened
    // sweep. The chord alone can admit excess thumb compression after a refusal.
    const stopped=cargo.motion && cargo.motion.from===cargo.motion.to;
    contacts.resolve(cad,packet,packet,staff,()=>{},physical,new Map([[worker,"produce"]]),dt,[],undefined,
      stopped?{pose:(id,fraction)=>crew.previewFraction(id,fraction),physical:()=>physical}:undefined);
    const a=contacts.last!.agents.get(worker)!;
    if(a.carried.produce)props.accept("produce",a.carried.produce);
    crew.commitFraction(worker,a.fraction);
    const raw=crew.frames()[0]!.sockets.pinch_grip_R,pinch=new Vector3(raw[0],raw[2],-raw[1]);
    const r=pour.observe(dt,originalKg,role,pinch,{world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape,wrench:makeWrench(i)});
    entered+=r.enteredKg;audit=r.wrench;
    if(audit&&!audit.feasible)reasons.add(audit.reason);
    const ang=tray.getWorldQuaternion(new Quaternion()).angleTo(new Quaternion().setFromAxisAngle(new Vector3(0,1,0),stations.soup.yaw));
    peakAngle=Math.max(peakAngle,ang);
    if(mode==="mid-pour-grip-loss-slips"&&!faultTriggered&&ang>0.28){
      faultTriggered=true;
    }else if(faultTriggered){
      angleAfterFault=Math.min(angleAfterFault,ang);
    }
    if(r.complete){complete=true;break;}
  }
  expect(complete).toBe(false);
  expect(entered).toBe(0);
  expect(audit).toBeDefined();
  expect(audit!.refusedSteps).toBeGreaterThan(0);
  if(mode==="mid-pour-grip-loss-slips"){
    expect(faultTriggered).toBe(true);
    expect(audit!.slippedSteps).toBeGreaterThan(0);
    expect(vegetableGripReading(audit)).toContain("Grip slipped");
    expect(angleAfterFault).toBeLessThan(peakAngle-0.05);
  }else{
    // Under reduced friction (mu=0.05), spherical-knob normal closure cannot sustain the pour past early tilt.
    expect(peakAngle).toBeLessThan(mode==="reduced-friction"?0.50:0.05);
    expect(audit!.feasible).toBe(false);
    if(mode==="reduced-friction"){
      expect(reasons.has("friction-slip")||reasons.has("pinch-exceeded")).toBe(true);
      expect(audit!.slippedSteps).toBeGreaterThan(0);
      expect(vegetableGripReading(audit)).toContain("Grip slipped");
    }else{
      expect(audit!.slippedSteps).toBe(0);
      expect(vegetableGripReading(audit)).toContain("Lift paused");
    }
    if(mode==="reduced-pinch"||mode==="removed-left-contact")expect(audit!.reason).toBe("pinch-exceeded");
    if(mode==="reduced-wrist-torque")expect(audit!.reason).toBe("wrist-torque-exceeded");
    if(mode==="separated-pads")expect(audit!.reason).toBe("separated-pads");
  }
},25000);

test("unconstrained free-carry 6-DOF wrench solver enforces bilateral support, friction, capacity, and pad geometry (frob-3kmgq)",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human");
  batch.completed.add("knife");props.update(batch);
  const tray=props.cargo.get("produce")!;
  const dyn=props.produceDynamicsLocal(batch.lots.produce.kg,true);
  const pose:RigidPose={p:[0,0,1.15],q:[0,0,0,1]};
  const rKnob=tray.getObjectByName("meal_grip_cook")!.position;
  const lKnob=tray.getObjectByName("meal_grip_cook_carry_left")!.position;
  const H_R:[number,number,number]=transformPoint(pose,[rKnob.x,-rKnob.z,rKnob.y]);
  const H_L:[number,number,number]=transformPoint(pose,[lKnob.x,-lKnob.z,lKnob.y]);
  const makePair=(hand:"R"|"L",c:[number,number,number],gapM=-0.0005):WrenchPadContact[]=>[
    {hand,link:`thumb_03_${hand}`,point:[c[0],c[1],c[2]+0.00875],normalIntoTray:[0,0,-1],gapM},
    {hand,link:`index_03_${hand}`,point:[c[0],c[1],c[2]-0.00875],normalIntoTray:[0,0,1],gapM},
  ];
  const baseDynamics={
    massKg:dyn.kg,
    comKitchen:transformPoint(pose,dyn.comLocalKitchen),
    inertiaWorld:rotateInertiaWorld(dyn.inertiaLocal,pose.q),
    linearAccelKitchen:[0,0,0] as [number,number,number],
    angularVelKitchen:[0,0,0] as [number,number,number],
    angularAccelKitchen:[0,0,0] as [number,number,number],
  };
  const wrists={R:[H_R[0]-0.07,H_R[1],H_R[2]-0.02] as [number,number,number],L:[H_L[0]-0.07,H_L[1],H_L[2]-0.02] as [number,number,number]};
  const bothPads=[...makePair("R",H_R),...makePair("L",H_L)];

  const ok=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads,wrists,freeCarry:true});
  expect(ok.feasible).toBe(true);
  expect(ok.mode).toBe("two-hand");
  expect(ok.forceResidualN).toBeLessThan(1e-9);
  expect(ok.momentResidualNm).toBeLessThan(1e-9);
  expect(ok.capacity.calibration).toBe("modeled");

  const missingLeft=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:makePair("R",H_R),wrists,freeCarry:true});
  expect(missingLeft.feasible).toBe(false);
  expect(missingLeft.reason).toBe("missing-support");

  const frictionless=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads,wrists,freeCarry:true,capacity:{padMu:0}});
  expect(frictionless.feasible).toBe(false);
  expect(frictionless.reason).toBe("friction-slip");

  const lowPinch=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads,wrists,freeCarry:true,capacity:{maxPinchN:5}});
  expect(lowPinch.feasible).toBe(false);
  expect(lowPinch.reason).toBe("pinch-exceeded");

  const lowWrist=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads,wrists,freeCarry:true,capacity:{maxWristTorqueNm:0.10}});
  expect(lowWrist.feasible).toBe(false);
  expect(lowWrist.reason).toBe("wrist-torque-exceeded");

  const lowHandForce=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads,wrists,freeCarry:true,capacity:{maxHandForceN:5}});
  expect(lowHandForce.feasible).toBe(false);
  expect(lowHandForce.reason).toBe("hand-force-exceeded");

  const separated=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads.map(p=>({...p,gapM:0.004})),wrists,freeCarry:true});
  expect(separated.feasible).toBe(false);
  expect(separated.reason).toBe("separated-pads");

  const pastGive=solveGraspWrench({dynamics:baseDynamics,rollerSupports:[],padContacts:bothPads.map(p=>({...p,gapM:-0.003})),wrists,freeCarry:true});
  expect(pastGive.feasible).toBe(false);
  expect(pastGive.reason).toBe("past-give");
});

test("solveLinearProgram and solveGraspWrench fail closed on NaN, Infinity, or degenerate geometry",()=>{
  // Valid 2-variable LP baseline: min x0 + 2*x1 s.t. x0 + x1 = 3, x0 <= 2, x >= 0 => x = (2, 1), obj = 4.
  const valid=solveLinearProgram([1,2],[[1,1]],[3],[[1,0]],[2]);
  expect(valid).not.toBeNull();
  expect(valid!.x[0]).toBeCloseTo(2,9);
  expect(valid!.x[1]).toBeCloseTo(1,9);
  expect(valid!.objective).toBeCloseTo(4,9);

  // Non-finite inputs or mismatched dimensions must never certify feasibility.
  expect(solveLinearProgram([1,NaN],[[1,1]],[3],[],[])).toBeNull();
  expect(solveLinearProgram([1,2],[[1,NaN]],[3],[],[])).toBeNull();
  expect(solveLinearProgram([1,2],[[1,1]],[NaN],[],[])).toBeNull();
  expect(solveLinearProgram([1,2],[[1,1]],[3],[[NaN,0]],[2])).toBeNull();
  expect(solveLinearProgram([1,2],[[1,1]],[3],[[1,0]],[Infinity])).toBeNull();
  expect(solveLinearProgram([1,2],[[1]],[3],[],[])).toBeNull();

  const dyn={massKg:2.5,comKitchen:[0,0,1.0] as [number,number,number]};
  const pads:WrenchPadContact[]=[
    {hand:"R",link:"thumb_03_R",point:[0.15,0,1.01],normalIntoTray:[0,0,-1],gapM:-0.0005},
    {hand:"R",link:"index_03_R",point:[0.15,0,0.99],normalIntoTray:[0,0,1],gapM:-0.0005},
    {hand:"L",link:"thumb_03_L",point:[-0.15,0,1.01],normalIntoTray:[0,0,-1],gapM:-0.0005},
    {hand:"L",link:"index_03_L",point:[-0.15,0,0.99],normalIntoTray:[0,0,1],gapM:-0.0005},
  ];
  const wrists={R:[0.15,-0.08,1.0] as [number,number,number],L:[-0.15,-0.08,1.0] as [number,number,number]};
  expect(solveGraspWrench({dynamics:dyn,rollerSupports:[],padContacts:pads,wrists,freeCarry:true}).feasible).toBe(true);

  const nanGap=solveGraspWrench({dynamics:dyn,rollerSupports:[],padContacts:[{...pads[0]!,gapM:NaN},...pads.slice(1)],wrists,freeCarry:true});
  expect(nanGap.feasible).toBe(false);
  expect(nanGap.reason).toBe("unbalanced");
  expect(nanGap.hands.R.activeContacts).toBe(1);

  const nanPoint=solveGraspWrench({dynamics:dyn,rollerSupports:[],padContacts:[{...pads[0]!,point:[NaN,0,1]},...pads.slice(1)],wrists,freeCarry:true});
  expect(nanPoint.feasible).toBe(false);
  expect(nanPoint.reason).toBe("unbalanced");

  const zeroNormal=solveGraspWrench({dynamics:dyn,rollerSupports:[],padContacts:[{...pads[0]!,normalIntoTray:[0,0,0]},...pads.slice(1)],wrists,freeCarry:true});
  expect(zeroNormal.feasible).toBe(false);
  expect(zeroNormal.reason).toBe("unbalanced");

  const nanMass=solveGraspWrench({dynamics:{...dyn,massKg:NaN},rollerSupports:[],padContacts:pads,wrists,freeCarry:true});
  expect(nanMass.feasible).toBe(false);
  expect(nanMass.reason).toBe("unbalanced");

  const negMass=solveGraspWrench({dynamics:{...dyn,massKg:-1},rollerSupports:[],padContacts:pads,wrists,freeCarry:true});
  expect(negMass.feasible).toBe(false);
  expect(negMass.reason).toBe("unbalanced");

  // NaN capacity must fail closed rather than behaving as unbounded Infinity.
  const nanPinch=solveGraspWrench({dynamics:dyn,rollerSupports:[],padContacts:pads,wrists,freeCarry:true,capacity:{maxPinchN:NaN}});
  expect(nanPinch.feasible).toBe(false);
  expect(nanPinch.reason).toBe("unbalanced");
});

test("reproduces the recorded t589.03 torso approach (+0.623 mm) and 7.64 deg turn refusal, and proves bilateral carry keeps clear separation (frob-3kmgq)",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human");
  batch.completed.add("knife");props.update(batch);
  const tray=props.cargo.get("produce")!;
  const baseSolid=visibleSolids(tray)[props.produceBaseShape]!;
  const rigManifest=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
  const crew=new KitchenStaffCrew(rigManifest);
  const root={x:11.697553425460113,y:10.653105516988354,yaw:0.19471537743063871};
  const from:RigidPose={
    p:[12.004939682837584,10.80399616372835,1.0927465098870912],
    q:[0.00013093792442142086,0.0005598421341307195,0.0970748834414644,0.9952769144498786],
  };
  const to:RigidPose={
    p:[12.00254220224155,10.875460058964187,1.0927465098870908],
    q:[0.00009335189044798677,0.000567321231534318,0.16316189710380097,0.9865991408700564],
  };
  // Verify the recorded attempted turn angle is 7.64 deg.
  const qDot=Math.abs(from.q[0]*to.q[0]+from.q[1]*to.q[1]+from.q[2]*to.q[2]+from.q[3]*to.q[3]);
  const turnDeg=2*Math.acos(Math.min(1,qDot))*180/Math.PI;
  expect(turnDeg).toBeCloseTo(7.64,1);

  crew.dispatch({staff_id:"chef-prep",preset:"p50",seq:1,at:root,goal:root,activity:"walk"});
  const frame=crew.frames()[0]!;
  const torsoVol=frame.volumes.find(v=>v.capsule_id==="torso_upper")!;
  // At t=589.033 s the loaded carry forward torso lean places the upper-chest capsule surface
  // at the recorded contact point [11.935423345, 10.699962588, 1.095335745] with normal n and +0.623296 mm gap.
  const recNormal:[number,number,number]=[0.9811523071632234,0.19323292753353122,-0.0010889743362039795];
  const recPoint:[number,number,number]=[11.935423345000086,10.699962587611791,1.0953357452627206];
  const recGap=0.0006232956345926521;
  const cx=recPoint[0]-(torsoVol.radius_m+0.5*recGap)*recNormal[0];
  const cy=recPoint[1]-(torsoVol.radius_m+0.5*recGap)*recNormal[1];
  const dx=cx-torsoVol.p0[0],dy=cy-torsoVol.p0[1],dz=recPoint[2]-torsoVol.p0[2];
  const torsoCap={
    kind:"capsule" as const,
    a:[torsoVol.p0[0]+dx,torsoVol.p0[1]+dy,torsoVol.p0[2]+dz] as [number,number,number],
    b:[torsoVol.p1[0]+dx,torsoVol.p1[1]+dy,torsoVol.p1[2]+dz] as [number,number,number],
    r:torsoVol.radius_m,
  };
  const startGap=solidGap(baseSolid,from,torsoCap,null).gap;
  expect(startGap).toBeCloseTo(recGap,6);
  // Across the unguarded 7.64 deg turn arc, the base stays strictly positive-clearance (> 0.3 mm).
  let minArcGap=Infinity;
  for(let i=0;i<=64;i++)minArcGap=Math.min(minArcGap,solidGap(baseSolid,interpolatePose({from,to},i/64),torsoCap,null).gap);
  expect(minArcGap).toBeGreaterThan(0.0003);

  // Under the live 1.5 mm navigation skin, attempting the 7.64 deg turn from +0.623 mm is conservatively refused (fraction 0).
  const world=new SpatialContactWorld({skin_m:0.0015,slideIterations:0});
  world.addFixture("torso",[{shape:torsoCap}]);
  world.registerAgent(vesselAgentDef("produce",[0,0,0],[baseSolid]));
  const refused=world.resolve([{id:"produce",root:{from,to},links:{body:{from,to}}}]).agents.get("produce")!;
  expect(refused.fraction).toBe(0);
  expect(refused.contacts[0]?.b.fixture).toBe("torso");

  // With the bilateral carry stance at the same root & yaw, shifting the tray to the 0.44 m bilateral carry reach
  // clears torso_upper by > 15 mm across the entire 7.64 deg turn so the swept step is accepted (fraction 1).
  const fwd=[Math.cos(root.yaw),Math.sin(root.yaw)] as const;
  const bilatFrom:RigidPose={p:[root.x+0.44*fwd[0],root.y+0.44*fwd[1],1.16-0.154],q:from.q};
  const bilatTo:RigidPose={p:[root.x+0.44*Math.cos(root.yaw+turnDeg*Math.PI/180),root.y+0.44*Math.sin(root.yaw+turnDeg*Math.PI/180),1.16-0.154],q:to.q};
  expect(solidGap(baseSolid,bilatFrom,torsoCap,null).gap).toBeGreaterThan(0.015);
  const accepted=world.resolve([{id:"produce",root:{from:bilatFrom,to:bilatTo},links:{body:{from:bilatFrom,to:bilatTo}}}]).agents.get("produce")!;
  expect(accepted.fraction).toBe(1);
  expect(accepted.contacts).toHaveLength(0);
});

let cachedBilateralAssets:Promise<{
  room:ReturnType<typeof manifestFromKitchenFiles>;
  baseKitchen:Group;
  baseEquip:Group;
  fullLab:ReturnType<typeof measureKitchenLab>;
  rigs:ReturnType<typeof parseStaffManifest>;
  installEquipmentContacts:(k:Group,m:unknown,e:Group)=>void;
  createKitchenMovers:(k:Group,m:unknown)=>ReturnType<typeof Object>;
  addRichKitchenProps:(s:Scene,w:number,d:number,h:number)=>Group;
}>|undefined;

function loadBilateralAssets(){
  return cachedBilateralAssets??=(async()=>{
    await MeshoptDecoder.ready;
    addPack("g1",new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin",import.meta.url)).arrayBuffer()),MeshoptDecoder);
    await initKitchenWasm();
    const meta=await Bun.file(new URL("assets/commissary_catering_3200.site_metadata.json",directory)).json();
    const room=manifestFromKitchenFiles(meta,scene);
    const [baseKitchen,baseEquip]=await Promise.all([read("assets/commissary_catering_3200.glb"),read("fixtures/equipment_contacts.glb")]);
    const {installEquipmentContacts}=await import(new URL("equipment.mjs",directory).href);
    const {createKitchenMovers,addRichKitchenProps}=await import(new URL("kitchen_scene.mjs",directory).href);
    const twin=await import(new URL("twin/frob_kitchen_twin.js",directory).href);
    twin.initSync({module:await bytes("twin/frob_kitchen_twin_bg.wasm")});
    const cold=await import(new URL("twin/frob_kitchen_cold.js",directory).href);
    cold.initSync({module:await bytes("twin/frob_kitchen_cold_bg.wasm")});
    const fullLab=withColdChain(withRangeBurners(lab,twin),cold);
    const rigs=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
    return {room,baseKitchen,baseEquip,fullLab,rigs,installEquipmentContacts,createKitchenMovers,addRichKitchenProps};
  })();
}

async function runLiveBilateralCircuit(preset:StaffPreset,hz:30|32,overrideCapacity?:Partial<GraspCapacityLimits>){
  const {room,baseKitchen,baseEquip,fullLab,rigs,installEquipmentContacts,createKitchenMovers,addRichKitchenProps}=await loadBilateralAssets();
  const kitchen=baseKitchen.clone(true),equip=baseEquip.clone(true);
  installEquipmentContacts(kitchen,scene,equip);
  const rootScene=new Scene();rootScene.add(kitchen);
  const movers=createKitchenMovers(kitchen,scene) as {rack:Group}&NonNullable<ConstructorParameters<typeof ServiceContacts>[1]>;
  rootScene.add(movers.rack);
  const shell=scene.room_shell;
  const equipment=addRichKitchenProps(rootScene,shell.width_m,shell.depth_m,shell.ceiling_height_m);
  const contacts=new ServiceContacts(kitchen,movers,equipment,scene.fixtures);
  const cadFleet=new KitchenCadFleet();rootScene.add(cadFleet.group);
  const controller=new CommissaryFleetController(room,"service");
  const props=await ready();
  const cell=new MealWorkcell({scene:rootScene,controller,cadFleet,contacts,manifest:scene,prepPreset:preset},stations,rigs,fullLab,props);
  if(overrideCapacity)cell.setProduceCarryCapacity(overrideCapacity);
  const batch=new KitchenMealService(stations,fullLab,"human","minestrone","storage");
  for(const done of ["board-setup","base","water","produce","beans","dry","wash","board","soup-water","knife","broth","beans-in"] as const){
    batch.completed.add(done);
  }
  batch.lots.base.at="soup";batch.lots.beans.at="soup";batch.lots["dry-pasta"].at="pasta";batch.lots.produce.at="board";
  cell.start("human","minestrone",batch);
  // Keep single-cook shift deterministic for the bilateral circuit test.
  (cell as unknown as {crew:{release(id:string):void;frames():unknown[]};people:unknown[]}).crew.release("chef-line");
  (cell as unknown as {crew:{frames():unknown[]};people:unknown[]}).people=
    (cell as unknown as {crew:{frames():unknown[]}}).crew.frames();

  const dt=1/hz,maxS=overrideCapacity?16:100;
  const idle={source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0} as const;
  let packet=controller.snapshot(),overlapTicks=0;
  for(let tick=0;tick<Math.ceil(maxS/dt);tick++){
    cell.beforeStep(dt,packet);
    packet=controller.step(dt,idle);
    cell.afterStep(packet);
    const cp=contacts.last?.agents.get("chef-prep");
    if(cp&&cp.contacts.some(c=>c.gap_m<0&&!c.compliant))overlapTicks++;
    if(batch.completed.has("load-veg")&&batch.completed.has("return-veg-tray")){
      const rel=cell.snapshot()!.releases;
      if(!rel.some(r=>r.id==="chef-prep"&&r.object==="produce"))break;
    }
  }
  const snap=cell.snapshot()!;
  const faults=contacts.grasp.faults();
  const loadVegDone=batch.completed.has("load-veg");
  const returnDone=batch.completed.has("return-veg-tray");
  const holder=batch.lots.produce.holder;
  cell.dispose();
  return {snap,faults,overlapTicks,loadVegDone,returnDone,holder};
}

test.each([
  ["p50",30],
  ["p50",32],
  ["p95",30],
  ["p95",32],
  ["p05",30],
  ["p05",32],
] as const)("unassisted live bilateral board->range->rack-pour->dish-return circuit passes for %s at %i Hz (frob-3kmgq)",async(preset,hz)=>{
  const {snap,faults,overlapTicks,loadVegDone,returnDone}=await runLiveBilateralCircuit(preset,hz);
  expect(loadVegDone).toBe(true);
  expect(returnDone).toBe(true);
  expect(overlapTicks).toBe(0);
  expect(faults).toHaveLength(0);

  // Unconstrained free carry (loaded + empty) is audited separately from the explicitly supported rack pour.
  const carry=snap.produceCarryWrench!;
  expect(carry).toBeDefined();
  expect(carry.loaded.feasible).toBe(true);
  expect(carry.loaded.refusedSteps).toBe(0);
  expect(carry.loaded.evaluatedSteps).toBeGreaterThan(500);
  expect(carry.loaded.opposedRightSteps).toBe(carry.loaded.evaluatedSteps);
  expect(carry.loaded.opposedLeftSteps).toBe(carry.loaded.evaluatedSteps);
  expect(carry.loaded.peakForceResidualN).toBeLessThan(1e-9);
  expect(carry.loaded.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(carry.loaded.capacity.calibration).toBe("modeled");

  expect(carry.empty.feasible).toBe(true);
  expect(carry.empty.evaluatedSteps).toBeGreaterThan(500);
  expect(carry.empty.opposedRightSteps).toBe(carry.empty.evaluatedSteps);
  expect(carry.empty.opposedLeftSteps).toBeGreaterThanOrEqual(carry.empty.evaluatedSteps-1);
  expect(carry.empty.peakForceResidualN).toBeLessThan(1e-9);
  expect(carry.empty.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(carry.empty.capacity.calibration).toBe("modeled");

  const pour=snap.vegetableTransfer!;
  expect(pour.complete).toBe(true);
  expect(pour.receivedKg).toBeGreaterThan(0.86);
  expect(pour.spilledTotalKg).toBe(0);
  expect(pour.wrench).toBeDefined();
  expect(pour.wrench!.warmStart).toBe(false);
  expect(pour.wrench!.feasible).toBe(true);
  expect(pour.wrench!.mode).toBe("two-hand");
  expect(pour.wrench!.refusedSteps).toBe(0);
  expect(pour.wrench!.slippedSteps).toBe(0);
  expect(pour.wrench!.peakForceResidualN).toBeLessThan(1e-9);
  expect(pour.wrench!.peakMomentResidualNm).toBeLessThan(1e-9);
},180000);

test.each([
  ["frictionless",{padMu:0}],
  ["over-capacity-pinch",{maxPinchN:8}],
] as const)("live MealWorkcell refuses unconstrained free-carry pickup under %s capacity gate (frob-3kmgq)",async(_label,cap)=>{
  const {loadVegDone,holder,overlapTicks,faults}=await runLiveBilateralCircuit("p50",30,cap);
  expect(loadVegDone).toBe(false);
  expect(holder).toBeNull();
  expect(overlapTicks).toBe(0);
  expect(faults).toHaveLength(0);
},120000);

test("bilateral board lift backs straight off the counter clear of prep-knife when Optimus is parked east of the board (frob-3kmgq)",async()=>{
  const {room,baseKitchen,baseEquip,fullLab,rigs,installEquipmentContacts,createKitchenMovers,addRichKitchenProps}=await loadBilateralAssets();
  const walkMap=new KitchenWalkMap(room.room_width_m,room.room_depth_m,room.static_aabbs,0.30,1.85);
  // Exact prep-relief-supply board stance and nearby Optimus witness where walkMap.retreat()
  // picks a -pi/4 west-southwest diagonal across the parked prep-knife.
  const boardStance:[number,number]=[1.5172476673661355,13.396266377603123];
  const optParked:[number,number]=[2.432248389698449,13.039357825147956];
  const diagonal=walkMap.retreat(boardStance,boardStance,Math.PI/2,[optParked]);
  expect(diagonal).toBeDefined();
  expect(diagonal![0]).toBeLessThan(boardStance[0]-0.25);

  const kitchen=baseKitchen.clone(true),equip=baseEquip.clone(true);
  installEquipmentContacts(kitchen,scene,equip);
  const rootScene=new Scene();rootScene.add(kitchen);
  const movers=createKitchenMovers(kitchen,scene) as {rack:Group}&NonNullable<ConstructorParameters<typeof ServiceContacts>[1]>;
  rootScene.add(movers.rack);
  const shell=scene.room_shell;
  const equipment=addRichKitchenProps(rootScene,shell.width_m,shell.depth_m,shell.ceiling_height_m);
  const contacts=new ServiceContacts(kitchen,movers,equipment,scene.fixtures);
  const cadFleet=new KitchenCadFleet();rootScene.add(cadFleet.group);
  const controller=new CommissaryFleetController(room,"service");
  const props=await ready();
  const cell=new MealWorkcell({scene:rootScene,controller,cadFleet,contacts,manifest:scene,prepPreset:"p50"},stations,rigs,fullLab,props);
  const batch=new KitchenMealService(stations,fullLab,"prep-relief-supply","minestrone","storage");
  for(const done of ["board-setup","base","water","produce","beans","dry","wash","board","soup-water","knife","broth","beans-in"] as const){
    batch.completed.add(done);
  }
  batch.lots.base.at="soup";batch.lots.beans.at="soup";batch.lots["dry-pasta"].at="pasta";batch.lots.produce.at="board";
  cell.start("prep-relief-supply","minestrone",batch);
  // Position chef-prep at the post-knife board stance and Optimus parked east of the board aisle.
  const prep=controller.robots.find(r=>r.archetype_id==="optimus")!;
  const optYaw=-3.0892862702696;
  prep.pose={t:[optParked[0],optParked[1],0],q:[0,0,Math.sin(optYaw/2),Math.cos(optYaw/2)]};
  prep.yaw_rad=optYaw;
  controller.setTaskPath(prep.id,[[optParked[0],optParked[1],0]],"Park east of board",{yaw:optYaw,toleranceM:0.025});
  (cell as unknown as {crew:{release(id:string):void;dispatch(cmd:unknown):void;frames():unknown[]};people:unknown[]}).crew.release("chef-line");
  (cell as unknown as {crew:{dispatch(cmd:unknown):void;frames():unknown[]};people:unknown[]}).crew.dispatch({
    staff_id:"chef-prep",seq:1,preset:"p50",activity:"walk",
    at:{x:boardStance[0],y:boardStance[1],yaw:Math.PI/2},
    goal:{x:boardStance[0],y:boardStance[1],yaw:Math.PI/2},
  });
  (cell as unknown as {crew:{frames():unknown[]};people:unknown[]}).people=
    (cell as unknown as {crew:{frames():unknown[]}}).crew.frames();

  const dt=1/30,idle={source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0} as const;
  let packet=controller.snapshot(),overlapTicks=0,knifeContacts=0,clearedStraightSouth=false,pickupX:number|null=null;
  for(let tick=0;tick<Math.ceil(110/dt);tick++){
    cell.beforeStep(dt,packet);
    packet=controller.step(dt,idle);
    cell.afterStep(packet);
    const cp=contacts.last?.agents.get("chef-prep");
    if(cp){
      if(cp.contacts.some(c=>c.gap_m<0&&!c.compliant))overlapTicks++;
      if(cp.contacts.some(c=>!c.compliant&&(c.a.fixture==="vessel:prep-knife"||c.b.fixture==="vessel:prep-knife"||c.a.agent==="prep-knife"||c.b.agent==="prep-knife"))){
        knifeContacts++;
      }
    }
    const snap=cell.snapshot()!;
    const cook=snap.people.find(p=>p.id==="chef-prep");
    if(batch.lots.produce.holder==="chef-prep"&&cook){
      if(pickupX===null)pickupX=cook.root.x;
      if(cook.root.y<=boardStance[1]-0.50&&Math.abs(cook.root.x-pickupX)<0.08&&Math.abs(cook.root.yaw-Math.PI/2)<0.12){
        clearedStraightSouth=true;
      }
    }
    if(batch.completed.has("load-veg")&&batch.completed.has("return-veg-tray")){
      if(!snap.releases.some(r=>r.id==="chef-prep"&&r.object==="produce"))break;
    }
  }
  const snap=cell.snapshot()!;
  const faults=contacts.grasp.faults();
  cell.dispose();

  expect(clearedStraightSouth).toBe(true);
  expect(knifeContacts).toBe(0);
  expect(overlapTicks).toBe(0);
  expect(faults).toHaveLength(0);
  expect(batch.completed.has("load-veg")).toBe(true);
  expect(batch.completed.has("return-veg-tray")).toBe(true);
  expect(snap.produceCarryWrench!.loaded.feasible).toBe(true);
  expect(snap.produceCarryWrench!.loaded.refusedSteps).toBe(0);
  expect(snap.produceCarryWrench!.empty.feasible).toBe(true);
  expect(snap.produceCarryWrench!.empty.refusedSteps).toBe(0);
  expect(snap.vegetableTransfer!.complete).toBe(true);
  expect(snap.vegetableTransfer!.receivedKg).toBeGreaterThan(0.86);
  expect(snap.vegetableTransfer!.spilledTotalKg).toBe(0);
  expect(snap.vegetableTransfer!.wrench!.refusedSteps).toBe(0);
},180000);

test("preserve_work_grip without work_point/gesture keeps both bilateral pinches locked after arrival instead of dropping into chop (frob-3kmgq)",async()=>{
  const {rigs}=await loadBilateralAssets();
  const crew=new KitchenStaffCrew(rigs);
  const dt=1/32;
  const start={x:5.0,y:10.0,yaw:0};
  crew.dispatch({
    staff_id:"chef-prep",seq:1,preset:"p50",at:start,goal:start,
    activity:"prep",gesture:"touch",carry_hand:"both",left_pinch:true,
    work_point:{x:5.45,y:9.84,z:1.16},
    left_work_point:{x:5.45,y:10.16,z:1.16},
    load:{id:"produce",mass_kg:3.3,size_m:[0.32,0.26,0.10]},
  });
  for(let i=0;i<32;i++)crew.step(dt);
  const before=crew.frames()[0]!;
  const origR=worldToCookLocal(before.root,before.sockets.pinch_grip_R);
  const origL=worldToCookLocal(before.root,before.sockets.pinch_grip_L);
  const origSpan=Math.hypot(origR[0]-origL[0],origR[1]-origL[1],origR[2]-origL[2]);

  // Simulate MealWorkcell's bilateral preserveDetour dispatch (activity: "prep", preserve_work_grip: true, no gesture/work_point).
  crew.dispatch({
    staff_id:"chef-prep",seq:2,
    goal:{x:5.35,y:10.15},
    activity:"prep",carry_hand:"both",preserve_work_grip:true,
    max_walk_accel_m_s2:0.50,max_yaw_rate_rad_s:0.50,max_yaw_accel_rad_s2:0.75,max_hand_accel_m_s2:0.75,
    load:{id:"produce",mass_kg:3.3,size_m:[0.32,0.26,0.10]},
  });
  let arrivedTicks=0,maxLocalDriftM=0,maxSpanErrM=0;
  for(let i=0;i<160;i++){
    const frame=crew.step(dt)[0]!;
    expect(frame.gesture).toBeNull();
    const curR=worldToCookLocal(frame.root,frame.sockets.pinch_grip_R);
    const curL=worldToCookLocal(frame.root,frame.sockets.pinch_grip_L);
    maxLocalDriftM=Math.max(
      maxLocalDriftM,
      Math.hypot(curR[0]-origR[0],curR[1]-origR[1],curR[2]-origR[2]),
      Math.hypot(curL[0]-origL[0],curL[1]-origL[1],curL[2]-origL[2]),
    );
    const span=Math.hypot(curR[0]-curL[0],curR[1]-curL[1],curR[2]-curL[2]);
    maxSpanErrM=Math.max(maxSpanErrM,Math.abs(span-origSpan));
    if(frame.phase==="working")arrivedTicks++;
  }
  expect(arrivedTicks).toBeGreaterThan(20);
  expect(maxLocalDriftM).toBeLessThan(0.002);
  expect(maxSpanErrM).toBeLessThan(0.001);
},30000);

test("P95 chef-line backs straight off soup-water at 32 Hz without wedging right fingers on vessel:base",async()=>{
  const {room,baseKitchen,baseEquip,fullLab,rigs,installEquipmentContacts,createKitchenMovers,addRichKitchenProps}=await loadBilateralAssets();
  const kitchen=baseKitchen.clone(true),equip=baseEquip.clone(true);
  installEquipmentContacts(kitchen,scene,equip);
  const rootScene=new Scene();rootScene.add(kitchen);
  const movers=createKitchenMovers(kitchen,scene) as {rack:Group}&NonNullable<ConstructorParameters<typeof ServiceContacts>[1]>;
  rootScene.add(movers.rack);
  const shell=scene.room_shell;
  const equipment=addRichKitchenProps(rootScene,shell.width_m,shell.depth_m,shell.ceiling_height_m);
  const contacts=new ServiceContacts(kitchen,movers,equipment,scene.fixtures);
  const cadFleet=new KitchenCadFleet();rootScene.add(cadFleet.group);
  const controller=new CommissaryFleetController(room,"service");
  const props=await ready();
  const cell=new MealWorkcell({scene:rootScene,controller,cadFleet,contacts,manifest:scene,prepPreset:"p50"},stations,rigs,fullLab,props);
  const batch=new KitchenMealService(stations,fullLab,"prep-relief-supply","minestrone","storage");
  for(const done of ["board-setup","base","water","produce","beans","dry","wash","board"] as const){
    batch.completed.add(done);
  }
  batch.lots.base.at="soup";batch.lots.beans.at="soup";batch.lots["dry-pasta"].at="pasta";batch.lots.produce.at="board";
  cell.start("prep-relief-supply","minestrone",batch);
  // Mirror the exact t=188s 32 Hz prep-relief-supply witness where quad-arm-01 sits north of soup,
  // triggering chef-line's post-soup-water detour around quad-arm-01.
  const quad=controller.robots.find(r=>r.archetype_id==="quad-arm")!;
  const quadYaw=0.42491694216089443;
  quad.pose={t:[12.269541,9.140844,0],q:[0,0,Math.sin(quadYaw/2),Math.cos(quadYaw/2)]};
  quad.yaw_rad=quadYaw;
  controller.setTaskPath(quad.id,[[12.274751,9.143269,0]],"Park north of soup",{yaw:quadYaw,toleranceM:0.025});
  const crew=(cell as unknown as {
    crew:{release(id:string):void;dispatch(cmd:unknown):void;frames():unknown[]};
    people:unknown[];commandSeq:number;
  });
  crew.crew.release("chef-prep");
  crew.crew.release("chef-line");
  crew.crew.dispatch({
    staff_id:"chef-prep",seq:++crew.commandSeq,preset:"p50",activity:"walk",
    at:{x:1.517276,y:13.396401,yaw:Math.PI/2},
    goal:{x:1.517276,y:13.396401,yaw:Math.PI/2},
  });
  crew.crew.dispatch({
    staff_id:"chef-line",seq:++crew.commandSeq,preset:"p95",activity:"walk",
    at:{x:13.76228,y:9.633457,yaw:Math.PI},
    goal:{x:13.76228,y:9.633457,yaw:Math.PI},
  });
  crew.people=crew.crew.frames();

  const dt=1/32,idle={source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0} as const;
  let packet=controller.snapshot(),sawValveRelease=false,baseFingerHits=0,clearedApron=false,soupStanceX=0;
  for(let tick=0;tick<32*30;tick++){
    cell.beforeStep(dt,packet);
    packet=controller.step(dt,idle);
    cell.afterStep(packet);
    const snap=cell.snapshot()!;
    const line=snap.people.find(p=>p.id==="chef-line");
    if(batch.assignments.get("chef-line")?.id==="soup-water"&&line){
      soupStanceX=line.root.x;
    }
    if(snap.releases.some(r=>r.id==="chef-line"&&r.object==="soup-addition-water-valve")){
      sawValveRelease=true;
    }
    const cl=contacts.last?.agents.get("chef-line");
    if(cl&&batch.completed.has("soup-water")){
      if(cl.contacts.some(c=>!c.compliant&&(c.b.fixture==="vessel:base"||c.a.fixture==="vessel:base"))){
        baseFingerHits++;
      }
    }
    if(batch.completed.has("soup-water")&&sawValveRelease&&line&&
        !snap.releases.some(r=>r.id==="chef-line")&&line.root.x<soupStanceX-0.30){
      clearedApron=true;
      break;
    }
  }
  cell.dispose();
  expect(batch.completed.has("soup-water")).toBe(true);
  expect(sawValveRelease).toBe(true);
  expect(baseFingerHits).toBe(0);
  expect(clearedApron).toBe(true);
},120000);

test("32 Hz vegetable pour with sub-millimetre seated pinchOffset lowers cleanly to rest without fixed-point stall",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"prep-relief-supply");
  const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
  batch.completed.add("knife");batch.lots.produce.holder="chef-prep";props.update(batch);
  const world=new SpatialContactWorld({skin_m:0.0015});
  world.addFixturesFromGltf(await read("assets/commissary_catering_3200.glb"));
  for(const prop of props.physical(batch).filter(p=>p.id==="stockpot-soup"||p.id==="soup-tipping-rest")){
    world.registerAgent(vesselAgentDef(prop.id,[0,0,0],visibleSolids(prop.mesh)));
    world.detachVessel(prop.id,kitchenLocalPoseFromThreeMatrix(prop.mesh.matrixWorld));
  }
  world.registerAgent(vesselAgentDef("carrier",[0,0,0],visibleSolids(tray)));
  const park=pour.parkedPose(),hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};
  const contact={world,carrier:"carrier",holder:"chef-prep",baseShape:props.produceBaseShape};
  const amount=batch.lots.produce.kg,dt=1/32;
  // Exact -0.90 mm horizontal / -0.08 mm vertical pinch offset recorded at t=539s on 32 Hz prep-relief-supply,
  // which previously produced a +0.005294 rad > advance (0.005273 rad) fixed-point stall during phase="lower".
  const recordedPinchOffset=new Vector3(-0.0009007756638,-0.0000843135425,-0.0000146414320);

  props.accept("produce",hover);
  let actual=hover,maxAngle=0,sawLower=false;
  let hand=props.cargoGripWorld("produce",new Vector3(),"cook")!.add(recordedPinchOffset);
  let lastTransfer=pour.observe(dt,amount,"cook",hand,contact);
  expect(pour.plan("cook").phase).toBe("seat");

  for(let tick=0;tick<32*12&&!pour.complete;tick++){
    const plan=pour.plan("cook");
    if(plan.phase==="lower")sawLower=true;
    const desiredHand=plan.phase==="seat"
      ?plan.target.clone().add(recordedPinchOffset)
      :plan.target.clone();
    const stepVec=desiredHand.clone().sub(hand).clampLength(0,0.20*dt);
    const nextHand=hand.clone().add(stepVec);
    const motion=pour.motion({from:asPose(hand),to:asPose(nextHand)},"cook",dt,"chef-prep",contact);
    const to=motion?.to??{q:actual.q,p:[actual.p[0]+stepVec.x,actual.p[1]-stepVec.z,actual.p[2]+stepVec.y] as [number,number,number]};
    const advance={from:actual,to};
    const resolved=world.resolve([{id:"carrier",root:advance,links:{body:advance}}]).agents.get("carrier")!;
    actual=interpolatePose(advance,resolved.fraction);
    props.accept("produce",actual);
    hand=plan.phase==="seat"
      ?props.cargoGripWorld("produce",new Vector3(),"cook")!.add(recordedPinchOffset)
      :hand.clone().lerp(nextHand,resolved.fraction);
    lastTransfer=pour.observe(dt,amount,"cook",hand,contact);
    const tilt=2*Math.acos(Math.min(1,Math.abs(actual.q[3])));
    if(tilt>maxAngle)maxAngle=tilt;
  }
  const finalTilt=2*Math.acos(Math.min(1,Math.abs(actual.q[3])));
  expect(maxAngle).toBeGreaterThan(0.8);
  expect(sawLower).toBe(true);
  expect(finalTilt).toBeLessThan(0.018);
  expect(pour.complete).toBe(true);
  expect(pour.plan("cook").phase).toBe("parked");
  expect(lastTransfer.receivedKg).toBeCloseTo(amount,6);
  expect(lastTransfer.spilledTotalKg).toBe(0);
},30000);

test("VegetablePour.observe audits in nowPose frame and motion CCD retries do not double-count or leak lastSlipped",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human");
  const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
  batch.completed.add("knife");batch.lots.produce.holder="chef-prep";props.update(batch);
  const world=new SpatialContactWorld({skin_m:0.0015});
  for(const prop of props.physical(batch).filter(p=>p.id==="stockpot-soup"||p.id==="soup-tipping-rest")){
    world.registerAgent(vesselAgentDef(prop.id,[0,0,0],visibleSolids(prop.mesh)));
    world.detachVessel(prop.id,kitchenLocalPoseFromThreeMatrix(prop.mesh.matrixWorld));
  }
  world.registerAgent(vesselAgentDef("carrier",[0,0,0],visibleSolids(tray)));

  const dt=1/30,amount=batch.lots.produce.kg,park=pour.parkedPose();
  const baseContact={world,carrier:"carrier",holder:"chef-prep",baseShape:props.produceBaseShape};
  const makePadsAtCurrentPose=(capacity?:Partial<GraspCapacityLimits>)=>{
    const dyn=props.produceDynamicsLocal(amount,true);
    const rPos=tray.getObjectByName("meal_grip_cook")!.getWorldPosition(new Vector3());
    const lPos=tray.getObjectByName("meal_grip_cook_left")!.getWorldPosition(new Vector3());
    const rK:[number,number,number]=[rPos.x,-rPos.z,rPos.y];
    const lK:[number,number,number]=[lPos.x,-lPos.z,lPos.y];
    const padContacts:WrenchPadContact[]=[
      {hand:"R",link:"thumb_03_R",point:[rK[0],rK[1],rK[2]+0.00875],normalIntoTray:[0,0,-1],gapM:-0.0005},
      {hand:"R",link:"index_03_R",point:[rK[0],rK[1],rK[2]-0.00875],normalIntoTray:[0,0,1],gapM:-0.0005},
      {hand:"L",link:"thumb_03_L",point:[lK[0],lK[1],lK[2]+0.00875],normalIntoTray:[0,0,-1],gapM:-0.0005},
      {hand:"L",link:"index_03_L",point:[lK[0],lK[1],lK[2]-0.00875],normalIntoTray:[0,0,1],gapM:-0.0005},
    ];
    const wrists={
      R:[rK[0]-0.07,rK[1],rK[2]-0.02] as [number,number,number],
      L:[lK[0]-0.07,lK[1],lK[2]-0.02] as [number,number,number],
    };
    return {dynamics:dyn,padContacts,wrists,warmStart:true,leftPinchWorld:lPos.clone(),...(capacity?{capacity}:{})};
  };

  // Seat on the tipping rack cleanly (transition approach -> seat -> tilt).
  // park sits at +1.5 mm above the roller nominal radius (matching world.skin), so the
  // 24-sided roller chord ripple leaves ~1.58 mm > skin; lower by 0.5 mm to seat within skin.
  const hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};
  const seated:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]-0.0005]};
  props.accept("produce",hover);
  pour.observe(dt,amount,"cook",props.cargoGripWorld("produce",new Vector3(),"cook")!,baseContact);
  expect(pour.plan("cook").phase).toBe("seat");
  props.accept("produce",seated);
  const seatedGrip=props.cargoGripWorld("produce",new Vector3(),"cook")!;
  pour.observe(dt,amount,"cook",seatedGrip,{...baseContact,wrench:makePadsAtCurrentPose()});
  expect(pour.plan("cook").phase).toBe("tilt");

  // Tilt slightly to get off the rear pads (angle > 0.005 rad) so slip-branch is active on refusal.
  const tiltPlan=pour.plan("cook");
  const liftHand=seatedGrip.clone().lerp(tiltPlan.target,0.5);
  const liftMotion=pour.motion({from:asPose(seatedGrip),to:asPose(liftHand)},"cook",dt,"chef-prep",{...baseContact,wrench:makePadsAtCurrentPose()})!;
  expect(liftMotion.to).not.toBe(liftMotion.from);
  props.accept("produce",liftMotion.to);
  const liftedGrip=props.cargoGripWorld("produce",new Vector3(),"cook")!;
  const afterLift=pour.observe(dt,amount,"cook",liftedGrip,{...baseContact,wrench:makePadsAtCurrentPose()});
  const baseEval=afterLift.wrench!.evaluatedSteps;
  const baseRefused=afterLift.wrench!.refusedSteps;
  const baseSlipped=afterLift.wrench!.slippedSteps;
  expect(afterLift.wrench!.lastStep!.rollerNormalN.length).toBeGreaterThan(0);

  // 1. Speculative CCD retry: trial 0 fails & triggers slip, then trial 1 succeeds at shorter dt.
  // observe() must record exactly ONE evaluated step with zero phantom refusals/slips.
  const nextTarget=pour.plan("cook").target;
  const badContact={...baseContact,wrench:makePadsAtCurrentPose({maxPinchN:1})};
  const goodContact={...baseContact,wrench:makePadsAtCurrentPose()};
  pour.motion({from:asPose(liftedGrip),to:asPose(nextTarget)},"cook",dt,"chef-prep",badContact);
  const retryMotion=pour.motion({from:asPose(liftedGrip),to:asPose(liftedGrip.clone().lerp(nextTarget,0.25))},"cook",dt/4,"chef-prep",goodContact)!;
  props.accept("produce",retryMotion.to);
  const retryGrip=props.cargoGripWorld("produce",new Vector3(),"cook")!;
  const afterRetry=pour.observe(dt,amount,"cook",retryGrip,{...baseContact,wrench:makePadsAtCurrentPose()});
  expect(afterRetry.wrench!.evaluatedSteps).toBe(baseEval+1);
  expect(afterRetry.wrench!.refusedSteps).toBe(baseRefused);
  expect(afterRetry.wrench!.slippedSteps).toBe(baseSlipped);
  expect(pour.plan("cook").key.startsWith("slip/")).toBe(false);

  // 2. Speculative slip followed by dt=0 CCD freeze must clear lastSlipped and not record a phantom slip.
  pour.motion({from:asPose(retryGrip),to:asPose(pour.plan("cook").target)},"cook",dt,"chef-prep",badContact);
  const frozenMotion=pour.motion({from:asPose(retryGrip),to:asPose(retryGrip)},"cook",0,"chef-prep",badContact)!;
  expect(frozenMotion.to).toBe(frozenMotion.from);
  const afterFreeze=pour.observe(dt,amount,"cook",retryGrip,{...baseContact,wrench:makePadsAtCurrentPose()});
  expect(afterFreeze.wrench!.evaluatedSteps).toBe(baseEval+2);
  expect(afterFreeze.wrench!.slippedSteps).toBe(baseSlipped);
  expect(pour.plan("cook").key.startsWith("slip/")).toBe(false);

  // 3. Post-step frame consistency: lift the tray +5 mm off the roller between prior and nowPose.
  // observe() must audit roller support at nowPose (lost roller contact), not at prior (supported).
  const detachedPose:RigidPose={q:retryMotion.to.q,p:[retryMotion.to.p[0],retryMotion.to.p[1],retryMotion.to.p[2]+0.005]};
  props.accept("produce",detachedPose);
  const detachedGrip=props.cargoGripWorld("produce",new Vector3(),"cook")!;
  const afterDetach=pour.observe(dt,amount,"cook",detachedGrip,{...baseContact,wrench:makePadsAtCurrentPose()});
  expect(afterDetach.wrench!.lastStep!.rollerNormalN).toEqual([]);
},30000);

test("VegetablePour.observe releases rear-pad surface contact rules if seating aborts before fulcrum alignment",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"hybrid");
  const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
  batch.completed.add("knife");batch.lots.produce.holder="cook";props.update(batch);
  const world=new SpatialContactWorld({skin_m:0.0015});
  let deckY=0;
  for(const prop of props.physical(batch).filter(p=>p.id==="stockpot-soup"||p.id==="soup-tipping-rest")){
    if(prop.id==="stockpot-soup")deckY=stockpotOpening(prop.mesh,"20qt").fixtureFloor;
    world.registerAgent(vesselAgentDef(prop.id,[0,0,0],visibleSolids(prop.mesh)));
    world.detachVessel(prop.id,kitchenLocalPoseFromThreeMatrix(prop.mesh.matrixWorld));
  }
  const source=visibleSolids(tray),park=pour.parkedPose();
  world.registerAgent(vesselAgentDef("carrier",[0,0,0],source));
  const hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};
  const contact={world,carrier:"carrier",holder:"cook",baseShape:props.produceBaseShape};
  const dt=1/30,amount=batch.lots.produce.kg;
  props.accept("produce",hover);
  pour.observe(dt,amount,"cook",props.cargoGripWorld("produce",new Vector3(),"cook")!,contact);
  expect(pour.plan("cook").phase).toBe("seat");

  // Step 1: engage rear pads while front gap exceeds world.skin so bearingContacts is populated.
  const rearPose:RigidPose={
    p:[14.374134958822772,8.193026580616992,deckY+0.3393460231650062],
    q:[.0004311103012375708,-.004347030636870311,.0000018739650195775948,.999990458687001],
  };
  props.accept("produce",rearPose);
  pour.observe(dt,amount,"cook",props.cargoGripWorld("produce",new Vector3(),"cook")!,contact);
  expect(pour["bearingContacts"].length).toBeGreaterThan(0);
  expect(pour["rearSeat"]).toBeDefined();
  const baseCompliance=world["compliance"].length;
  expect(baseCompliance).toBeGreaterThan(0);

  // Step 2: touch front roller within skin while staying >= 1.9 mm above fulcrum so rearSeat clears
  // without engaging `supported`.
  const highFrontPose:RigidPose={p:[park.p[0],park.p[1],park.p[2]+0.0022],q:park.q};
  const roller=world.fixtureSolids("vessel:soup-tipping-rest")[0]!;
  const frontGapAtHigh=solidGap(source[props.produceBaseShape]!,highFrontPose,roller.solid,null).gap;
  // Adjust z so frontGap is just inside world.skin (<= 0.0015) while |pivot.y - fulcrum.y| >= 0.0019.
  const tunedPose:RigidPose={
    p:[park.p[0],park.p[1],park.p[2]+Math.max(0.0020,0.0022-(frontGapAtHigh-0.0010))],
    q:park.q,
  };
  const tunedGap=solidGap(source[props.produceBaseShape]!,tunedPose,roller.solid,null).gap;
  if(tunedGap<=world.skin){
    props.accept("produce",tunedPose);
    pour.observe(dt,amount,"cook",props.cargoGripWorld("produce",new Vector3(),"cook")!,contact);
    expect(pour["rearSeat"]).toBeUndefined();
    expect(pour["supported"]).toBeUndefined();
    expect(pour["bearingContacts"].length).toBeGreaterThan(0);
  }else{
    // Simulate the exact intermediate state directly if geometry pins frontGap > skin at +2.0 mm.
    pour["rearSeat"]=undefined;
  }

  // Step 3: lose grip while !supported and rearSeat === undefined; bearingContacts must still be released.
  const detachedPinch=props.cargoGripWorld("produce",new Vector3(),"cook")!.clone().add(new Vector3(0,0.15,0));
  pour.observe(dt,amount,"cook",detachedPinch,contact);
  expect(pour["bearingContacts"]).toHaveLength(0);
  expect(world["compliance"].length).toBe(0);
},30000);

test("VegetablePour rear-pad seat plan rotates bilateral leftTarget around rear pivot and preserves leftPinchOffset",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"hybrid");
  const tray=props.cargo.get("produce")!,pour=props.vegetablePour;
  batch.completed.add("knife");batch.lots.produce.holder="cook";props.update(batch);
  const world=new SpatialContactWorld({skin_m:0.0015});
  let deckY=0;
  for(const prop of props.physical(batch).filter(p=>p.id==="stockpot-soup"||p.id==="soup-tipping-rest")){
    if(prop.id==="stockpot-soup")deckY=stockpotOpening(prop.mesh,"20qt").fixtureFloor;
    world.registerAgent(vesselAgentDef(prop.id,[0,0,0],visibleSolids(prop.mesh)));
    world.detachVessel(prop.id,kitchenLocalPoseFromThreeMatrix(prop.mesh.matrixWorld));
  }
  const source=visibleSolids(tray),park=pour.parkedPose();
  world.registerAgent(vesselAgentDef("carrier",[0,0,0],source));
  const hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};
  const dt=1/32,amount=batch.lots.produce.kg;
  const baseContact={world,carrier:"carrier",holder:"cook",baseShape:props.produceBaseShape};
  props.accept("produce",hover);
  pour.observe(dt,amount,"cook",props.cargoGripWorld("produce",new Vector3(),"cook")!,baseContact);
  expect(pour.plan("cook",true).phase).toBe("seat");

  const rearPose:RigidPose={
    p:[14.374134958822772,8.193026580616992,deckY+0.3393460231650062],
    q:[.0004311103012375708,-.004347030636870311,.0000018739650195775948,.999990458687001],
  };
  props.accept("produce",rearPose);
  const rightGrip=props.cargoGripWorld("produce",new Vector3(),"cook")!;
  const leftGrip=props.cargoCarryLeftGripWorld("produce",new Vector3())!;
  const leftOffset=new Vector3(0.0004,-0.0006,0.0003);
  const wrenchStub:PourWrenchContext={
    dynamics:props.produceDynamicsLocal(amount,true),
    padContacts:[],
    wrists:{},
    leftPinchWorld:leftGrip.clone().add(leftOffset),
    carryLeftHeld:true,
  };
  pour.observe(dt,amount,"cook",rightGrip,{...baseContact,wrench:wrenchStub});
  const plan=pour.plan("cook",true);
  expect(plan.key).toBe("seat/rear-pad");
  expect(plan.leftTarget).toBeDefined();
  // Pure translation (grips.left - grips.right + plan.target) drops leftTarget further than true rotation
  // around rear.pivot because meal_grip_cook sits 22 mm forward of meal_grip_cook_carry_left.
  const translatedLeft=leftGrip.clone().sub(rightGrip).add(plan.target);
  expect(plan.leftTarget!.distanceTo(translatedLeft)).toBeGreaterThan(0.0005);
  // Preserves leftPinchOffset relative to the rotated left knob.
  const seat=pour["rearSeat"]!;
  const rotatedLeft=leftGrip.clone().sub(seat.pivot).applyAxisAngle(seat.axis,seat.travel).add(seat.pivot);
  expect(plan.leftTarget!.clone().sub(rotatedLeft).distanceTo(leftOffset)).toBeLessThan(1e-9);
},30000);

test.each([
  ["trayYaw -0.03 rad (bisection + rear-pad seat stall repro)",{yaw:-0.03,pitch:0}],
  ["trayPitch +0.015 rad (rear-pad seat rotation with bilateral carry)",{yaw:0,pitch:0.015}],
] as const)("perturbed board-deposited produce seats and pours cleanly at 32 Hz with zero index_03_L stall or wrench refusal: %s",async(_label,perturb)=>{
  const {room,baseKitchen,baseEquip,fullLab,rigs,installEquipmentContacts,createKitchenMovers,addRichKitchenProps}=await loadBilateralAssets();
  const kitchen=baseKitchen.clone(true),equip=baseEquip.clone(true);
  installEquipmentContacts(kitchen,scene,equip);
  const rootScene=new Scene();rootScene.add(kitchen);
  const movers=createKitchenMovers(kitchen,scene) as {rack:Group}&NonNullable<ConstructorParameters<typeof ServiceContacts>[1]>;
  rootScene.add(movers.rack);
  const shell=scene.room_shell;
  const equipment=addRichKitchenProps(rootScene,shell.width_m,shell.depth_m,shell.ceiling_height_m);
  const contacts=new ServiceContacts(kitchen,movers,equipment,scene.fixtures);
  const cadFleet=new KitchenCadFleet();rootScene.add(cadFleet.group);
  const controller=new CommissaryFleetController(room,"service");
  const props=await ready();
  const cell=new MealWorkcell({scene:rootScene,controller,cadFleet,contacts,manifest:scene,prepPreset:"p50"},stations,rigs,fullLab,props);
  const batch=new KitchenMealService(stations,fullLab,"prep-relief-supply","minestrone","storage");
  for(const done of ["board-setup","water","base","produce","beans","dry","wash","board","soup-water","knife"] as const){
    batch.completed.add(done);
  }
  batch.lots.base.at="soup";batch.lots.beans.at="soup";batch.lots["dry-pasta"].at="pasta";batch.lots.produce.at="board";
  cell.start("prep-relief-supply","minestrone",batch);

  const opt=controller.robots.find(r=>r.archetype_id==="optimus")!;
  opt.pose={t:[7.187,14.443,0],q:[0,0,Math.sin(-1.616/2),Math.cos(-1.616/2)]};
  opt.yaw_rad=-1.616;
  controller.setTaskPath(opt.id,[[7.187,14.443,0]],"Hold for service",{yaw:-1.616,toleranceM:0.025});
  const quad=controller.robots.find(r=>r.archetype_id==="quad-arm")!;
  quad.pose={t:[12.309,6.241,0],q:[0,0,Math.sin(-1.572/2),Math.cos(-1.572/2)]};
  quad.yaw_rad=-1.572;
  controller.setTaskPath(quad.id,[[12.309,6.241,0]],"Hold for service",{yaw:-1.572,toleranceM:0.025});

  const tray=props.cargo.get("produce")!;
  (props as unknown as {seat(node:unknown,id:string,at:string):void;deposited:Map<string,{at:string;pose:RigidPose}>}).seat(tray,"produce","board");
  tray.updateMatrixWorld(true);
  const pos=tray.position.clone();
  const q=tray.quaternion.clone().premultiply(
    new Quaternion().setFromAxisAngle(new Vector3(0,1,0),perturb.yaw)
      .multiply(new Quaternion().setFromAxisAngle(new Vector3(0,0,1),perturb.pitch)),
  );
  (props as unknown as {deposited:Map<string,{at:string;pose:RigidPose}>}).deposited.set("produce",{
    at:"board",
    pose:kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(pos,q,new Vector3(1,1,1))),
  });
  tray.position.copy(pos);tray.quaternion.copy(q);tray.updateMatrixWorld(true);

  const internal=cell as unknown as {crew:{release(id:string):void;dispatch(cmd:unknown):void;frames():unknown[]};people:unknown[]};
  internal.crew.release("chef-prep");internal.crew.release("chef-line");
  internal.crew.dispatch({
    staff_id:"chef-prep",seq:1,preset:"p50",activity:"walk",
    at:{x:1.515717,y:13.409047,yaw:Math.PI/2},goal:{x:1.515717,y:13.409047,yaw:Math.PI/2},
  });
  internal.crew.dispatch({
    staff_id:"chef-line",seq:2,preset:"p95",activity:"walk",
    at:{x:13.830334,y:9.758311,yaw:2.015419},goal:{x:13.830334,y:9.758311,yaw:2.015419},
  });
  internal.people=internal.crew.frames();

  const dt=1/32,idle={source:"idle",frame_seq:0,latency_ms:0,collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:0} as const;
  let packet=controller.snapshot(),overlapTicks=0,indexBlockTicks=0,rearSeatSeen=false;
  for(let tick=0;tick<32*70;tick++){
    cell.beforeStep(dt,packet);
    packet=controller.step(dt,idle);
    cell.afterStep(packet);
    const cp=contacts.last?.agents.get("chef-prep");
    if(cp?.contacts.some(c=>c.gap_m<0&&!c.compliant))overlapTicks++;
    const snap=cell.snapshot()!;
    const lv=snap.assignments.find(a=>a.id==="load-veg");
    if(lv?.blocking?.[2]==="index_03_L")indexBlockTicks++;
    if(props.vegetablePour.plan("cook",true).key==="seat/rear-pad")rearSeatSeen=true;
    if(batch.completed.has("load-veg"))break;
  }
  const snap=cell.snapshot()!;
  const faults=contacts.grasp.faults();
  cell.dispose();

  expect(batch.completed.has("load-veg")).toBe(true);
  expect(overlapTicks).toBe(0);
  expect(indexBlockTicks).toBe(0);
  expect(faults).toHaveLength(0);
  if(perturb.pitch>0)expect(rearSeatSeen).toBe(true);
  expect(snap.produceCarryWrench!.loaded.feasible).toBe(true);
  expect(snap.produceCarryWrench!.loaded.refusedSteps).toBe(0);
  expect(snap.vegetableTransfer!.complete).toBe(true);
  expect(snap.vegetableTransfer!.receivedKg).toBeGreaterThan(0.86);
  expect(snap.vegetableTransfer!.spilledTotalKg).toBe(0);
  expect(snap.vegetableTransfer!.wrench!.refusedSteps).toBe(0);
},180000);
