import {expect,test} from "bun:test";
import {InstancedMesh,Matrix4,Quaternion,Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {MealProps} from "./kitchen/meal_props";
import {stockpotOpening} from "./kitchen/meal_pot_filler";
import {KitchenMealService,mealStations,type MealRole} from "./kitchen/meal_service";
import {measureKitchenLab} from "./kitchen/meal_thermal";
import {ServiceContacts,visibleSolids} from "./kitchen/meal_contacts";
import {KitchenStaffCrew,parseStaffManifest} from "./kitchen/kitchen_staff";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {CommissaryFleetController} from "./kitchen/lie_fleet";
import {interpolatePose,kitchenLocalPoseFromThreeMatrix,planarPose,SpatialContactWorld,vesselAgentDef,type RigidPose} from "./kitchen/spatial_contacts";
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

for(const {role,setup} of [{role:"cook",setup:"open"},{role:"humanoid",setup:"open"},
  {role:"cook",setup:"closed"},{role:"cook",setup:"partial"},{role:"cook",setup:"parked"},
  {role:"cook",setup:"pot moved"}] as const){
  const covered=setup==="closed"||setup==="pot moved";
  const name=setup==="closed"?"an actual closed stockpot lid refuses every released parcel and preserves the full outside mass":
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
    world.registerAgent({id:"carrier",kind:"kinematic",links:[{id:"body",shapes:source}]});
    const hover:RigidPose={q:park.q,p:[park.p[0],park.p[1],park.p[2]+0.075]};props.accept("produce",hover);
    const amount=batch.lots.produce.kg,dt=1/30,phases=new Set<string>();
    let actual=hover,maxAir=0,firstRelease=false,delta=0,spilled=0,lastContact="",receipt="",frozen=false,positioned=false;
    for(let k=0;k<660;k++){
      const plan=pour.plan(role),pinch=props.cargoGripWorld("produce",new Vector3(),role)!;
      phases.add(plan.phase);
      const motion=plan.target.clone().sub(pinch).clampLength(0,0.20*dt);
      const destination=pinch.clone().add(motion);
      const proposed=pour.motion({from:asPose(pinch),to:asPose(destination)},role,dt);
      if(plan.phase==="tilt"&&!frozen){
        const still=pour.motion({from:asPose(pinch),to:asPose(pinch)},role,dt)!;
        expect(Math.abs(still.to.q.reduce((s,x,i)=>s+x*actual.q[i]!,0))).toBeCloseTo(1,7);
        for(let j=0;j<25;j++)expect(pour.observe(dt,amount,role,pinch).enteredKg).toBe(0);
        // A fast wrist can reach the 6° waypoint before the rate-limited metal. The next
        // stationary wrist observation must still turn the loaded carrier about its real bearing.
        const end=asPose(plan.target),first=pour.motion({from:asPose(pinch),to:end},role,dt/4)!;
        const step=world.resolve([{id:"carrier",root:first,links:{body:first}}]).agents.get("carrier")!;
        actual=interpolatePose(first,step.fraction);props.accept("produce",actual);
        const next=pour.motion({from:end,to:end},role,dt/4)!;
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
      const report=pour.observe(dt,amount,role,accepted);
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
    expect(pour.observe(dt,amount,role,props.cargoGripWorld("produce",new Vector3(),role)!).enteredKg).toBe(0);
    batch.lots.produce.kg=0;batch.lots.produce.at="soup";batch.lots.produce.holder=null;props.update(batch);
    expect(tray.visible).toBe(true);expect(props.physical(batch).find(p=>p.id==="produce")?.holder).toBeNull();
  },20000);
}

test("a wrong or absent grip cannot arm the pour; the cooked-inventory opening retains the original empty carrier",async()=>{
  const props=await ready(),pour=props.vegetablePour,batch=new KitchenMealService(stations,lab,"human");
  props.update(batch);const wrong=new Vector3(-35,0,-30),role:MealRole="cook";
  for(let i=0;i<70;i++)expect(pour.observe(1/30,batch.lots.produce.kg,role,wrong).receivedKg).toBe(0);
  expect(pour.plan(role).phase).toBe("approach");
  props.reset();props.update(new KitchenMealService(stations,lab,"human","minestrone","pass"));
  const carrier=props.cargo.get("produce")!;
  expect(carrier.visible).toBe(true);expect(pour.onTray).toBe(0);
  expect(kitchenLocalPoseFromThreeMatrix(carrier.matrixWorld).p).toEqual(pour.parkedPose().p);
  expect(visibleSolids(carrier).length).toBeGreaterThan(12);
});

test("the original staff rig actuates the whole stockpot transfer from an incoming tray held at its actual right pinch",async()=>{
  const props=await ready(),batch=new KitchenMealService(stations,lab,"human"),role="cook",worker="chef-prep";
  const rig=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",directory)).json());
  const crew=new KitchenStaffCrew(rig),cad=new KitchenCadFleet(),fleet=new CommissaryFleetController(undefined,"service");
  fleet.startServiceShift("human");const packet=fleet.snapshot();
  const contacts=new ServiceContacts(await read("assets/commissary_catering_3200.glb"));
  batch.completed.add("knife");props.update(batch);
  const pour=props.vegetablePour,dt=1/30,originalKg=batch.lots.produce.kg,tray=props.cargo.get("produce")!;
  // The transfer begins with a cook already carrying diced vegetables. Board pickup and transport
  // belong to the storage-start replay. This initial condition fits the real bail to the live palm.
  const parked=pour.parkedPose();props.accept("produce",parked);
  const seat=pour.plan(role).stancePoint,goal={x:seat.x-0.295,y:-seat.z+0.115,yaw:stations.soup.yaw};
  crew.dispatch({staff_id:worker,preset:"p50",seq:1,at:goal,goal,activity:"prep",gesture:"touch",free_hand:"tuck",
    work_point:{x:seat.x-0.14,y:-seat.z,z:seat.y+0.075}});
  for(let i=0;i<60;i++)crew.step(dt);
  const initial=crew.frames()[0]!.sockets.pinch_grip_R,rawGrip=props.cargoGripWorld("produce",new Vector3(),role)!;
  const shift=new Vector3(initial[0],initial[2],-initial[1]).sub(rawGrip);
  props.accept("produce",{q:parked.q,p:[parked.p[0]+shift.x,parked.p[1]-shift.z,parked.p[2]+shift.y]});
  batch.lots.produce.holder=worker;
  let last="",seq=1,summary="",entered=0,complete=false;
  for(let i=0;i<1250;i++){
    const plan=pour.plan(role),k=plan.key,point=plan.target;
    if(last!==k){
      crew.dispatch({staff_id:worker,preset:"p50",seq:++seq,goal,activity:"prep",
        gesture:"touch",free_hand:"tuck",work_point:{x:point.x,y:-point.z,z:point.y}});
      last=k;
    }
    const staff=crew.propose(dt),physical=props.physical(batch,staff),cargo=physical.find(item=>item.id==="produce")!;
    const from=staff[0]!.sockets_from.pinch_grip_R,to=staff[0]!.sockets_to.pinch_grip_R;
    cargo.motion=pour.motion({from:planarPose(from[0],from[1],0,from[2]),to:planarPose(to[0],to[1],0,to[2])},role,dt)??undefined;
    contacts.resolve(cad,packet,packet,staff,()=>{},physical,new Map([[worker,"produce"]]),dt,[]);
    const a=contacts.last!.agents.get(worker)!;
    if(a.carried.produce)props.accept("produce",a.carried.produce);
    crew.commitFraction(worker,a.fraction);
    const raw=crew.frames()[0]!.sockets.pinch_grip_R,pinch=new Vector3(raw[0],raw[2],-raw[1]);
    const grip=props.cargoGripWorld("produce",new Vector3(),role)!;
    const r=pour.observe(dt,originalKg,role,pinch);
    entered+=r.enteredKg;
    if(r.complete&&contacts.world.restingSupport("produce",kitchenLocalPoseFromThreeMatrix(tray.matrixWorld),"vessel:soup-tipping-rest",0.002,0.88)){complete=true;break;}
    summary=JSON.stringify({step:k,entered,offset:pinch.distanceTo(point),toGrip:pinch.distanceTo(grip),
      point:point.toArray(),pinch:pinch.toArray(),fraction:a.fraction,hit:a.contacts[0]});
  }
  expect(complete,summary).toBe(true);expect(entered).toBeCloseTo(originalKg,9);
  expect(contacts.last!.stats.staticSolids).toBeGreaterThan(1000);
},20000);
