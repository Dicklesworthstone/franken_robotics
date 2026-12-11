import {expect,test} from "bun:test";
import {Box3,BoxGeometry,CylinderGeometry,Group,InstancedMesh,Matrix4,Mesh,Quaternion,Raycaster,Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {MealProps} from "./kitchen/meal_props";
import {VEGETABLE_POUR_COOK_STANCE} from "./kitchen/meal_pour";
import {stockpotOpening} from "./kitchen/meal_pot_filler";
import {KitchenMealService,mealStations,type MealRole} from "./kitchen/meal_service";
import {measureKitchenLab} from "./kitchen/meal_thermal";
import {ServiceContacts,visibleSolids} from "./kitchen/meal_contacts";
import {KitchenStaffCrew,parseStaffManifest} from "./kitchen/kitchen_staff";
import {handModel} from "./kitchen/staff_hand_contacts";
import {sideGripCarry} from "./kitchen/meal_workcell";
import {solidsFootprint} from "./kitchen/meal_traffic";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {CommissaryFleetController} from "./kitchen/lie_fleet";
import {composePose,interpolatePose,kitchenLocalPoseFromThreeMatrix,planarPose,solidGap,SpatialContactWorld,staffAgentDef,vesselAgentDef,type RigidPose} from "./kitchen/spatial_contacts";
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
  let last="",seq=1,summary="",entered=0,complete=false,rackHit=false;
  for(let i=0;i<1250;i++){
    const plan=pour.plan(role),k=plan.key,point=plan.target;
    if(last!==k){
      crew.dispatch({staff_id:worker,preset:"p50",seq:++seq,goal,activity:"prep",
        gesture:"touch",free_hand:"tuck",work_point:{x:point.x,y:-point.z,z:point.y}});
      last=k;
    }
    const staff=crew.propose(dt),physical=props.physical(batch,staff),cargo=physical.find(item=>item.id==="produce")!;
    const from=staff[0]!.sockets_from.pinch_grip_R,to=staff[0]!.sockets_to.pinch_grip_R;
    cargo.motion=pour.motion({from:planarPose(from[0],from[1],0,from[2]),to:planarPose(to[0],to[1],0,to[2])},role,dt,worker)??undefined;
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
    const r=pour.observe(dt,originalKg,role,pinch,{world:contacts.world,carrier:"produce",holder:worker,baseShape:props.produceBaseShape});
    entered+=r.enteredKg;
    if(r.complete&&contacts.world.restingSupport("produce",kitchenLocalPoseFromThreeMatrix(tray.matrixWorld),"vessel:soup-tipping-rest",0.002,0.88)){complete=true;break;}
    summary=JSON.stringify({step:k,entered,offset:pinch.distanceTo(point),toGrip:pinch.distanceTo(grip),
      point:point.toArray(),pinch:pinch.toArray(),fraction:a.fraction,hit:a.contacts[0]});
  }
  if(stance!=="working stance"){expect(rackHit,summary).toBe(true);expect(complete).toBe(false);expect(entered).toBe(0);return;}
  expect(complete,summary).toBe(true);expect(entered).toBeCloseTo(originalKg,9);
  expect(contacts.last!.stats.staticSolids).toBeGreaterThan(1000);
},20000);
