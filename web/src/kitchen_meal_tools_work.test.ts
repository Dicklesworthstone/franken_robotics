import { expect, test } from "bun:test";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { Box3, InstancedMesh, Matrix4, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { HotPanCarry } from "./kitchen/meal_hot_carry";
import { MealProps } from "./kitchen/meal_props";
import { MealUtensil } from "./kitchen/meal_utensils";
import { visibleSolids } from "./kitchen/meal_contacts";
import { KitchenMealService, mealStations, type MealAssignment, type MealWorker } from "./kitchen/meal_service";
import { ColdStockDoor } from "./kitchen/cold_stock";
import { servingShelf } from "./kitchen/meal_side";
import { broccoliScoopPoint } from "./kitchen/meal_side_props";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { interpolatePose, kitchenLocalPoseFromThreeMatrix, meshSolids, solidGap, SpatialContactWorld, type RigidPose, type SolidShape, vesselAgentDef } from "./kitchen/spatial_contacts";
import * as wasm from "../static/kitchen/thermal/fs_kitchen_engine.js";
const dir=new URL("../static/kitchen/",import.meta.url);
const raw=await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json",dir)).json();
const stations=mealStations(raw.fixtures);
const rig=parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json",dir)).json());
wasm.initSync({module:await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm",dir)).arrayBuffer()});
const lab=measureKitchenLab(wasm);
const props=()=>MealProps.load(stations,async id=>(await new GLTFLoader().parseAsync(
  await Bun.file(new URL("meal/"+id+".glb",dir)).arrayBuffer(),"")).scene);
const tableId="fx_"+stations.pass.fixture.replaceAll("-","_");
const loadScene=async (file:string)=>(await new GLTFLoader().parseAsync(await Bun.file(new URL(file,dir)).arrayBuffer(),"")).scene;
const [room,hardware]=await Promise.all([loadScene("assets/commissary_catering_3200.glb"),loadScene("fixtures/equipment_contacts.glb")]);
const {installEquipmentContacts}=await import(new URL("equipment.mjs",dir).href);
const table=installEquipmentContacts(room,raw,hardware).get(stations.pass.fixture+"__table");
room.updateMatrixWorld(true);
const tableSolids=meshSolids(table).map(shape=>({shape,node:table.name}));

function atJob(id:MealAssignment["id"]) {
  const b=new KitchenMealService(stations,lab,"human","soup-and-broccoli",id==="serve"?"pass":"storage");
  const cooks:MealWorker[]=Array.from({length:3},(_,i)=>({id:"cook"+i,role:"cook",position:[0,0],atDock:()=>true,
    handReady:a=>a.id!==id}));
  for(let i=0;i<8000;i++){
    b.advance(1,cooks);
    const a=[...b.assignments.values()].find(a=>a.id===id);
    if(a)return {b,a};
  }
  throw new Error("Production kitchen did not dispatch "+id);
}
/** The station is exercised by the real swept-proposal and accepted FK interfaces. Fixture routing is tested
 * separately by the complete commissary replay. A held metal pose is deliberately never advanced by a rejected sweep. */
function perform(b:KitchenMealService,a:MealAssignment,p:MealProps,limit:number,runClock=false,bladeTouch?:boolean) {
  const actor=new KitchenStaffCrew(rig),keys=new Set<string>();
  const dt=1/30,poses=new Map<string,Vector3>();
  let last="",receipt="",seq=0,anyContact=false,released=false,heldOnce=false,blockedChecked=false;
  let peakW=0,minPourC=Infinity,frozenCutChecked=false,flangesCleared=false,hoverChecked=false;
  let rackHoverChecked=false;
  const parkedRotation=p.knife.mesh.getWorldQuaternion(new Quaternion());
  let liftingEdge:{rotation:Quaternion;bellyY:number}|undefined;
  const start=b.elapsedS,electricity=()=>b.soup.passHeatJ+b.pasta.passHeatJ+b.side.passHeatJ;
  const world=new SpatialContactWorld(),hotel=p.cargo.get("soup-pan")!;
  if(a.id==="serve"){
    room.add(p.root);
    world.addFixture(tableId,tableSolids);
    world.registerAgent(vesselAgentDef("soup-pan",[0,0,0],visibleSolids(hotel)));
  }
  const id=a.id==="knife"?"prep-knife":"service-ladle", rackId=id+"-rest";
  const parts=p.physical(b), utensil=parts.find(prop=>prop.id===id)!.mesh, rack=parts.find(prop=>prop.id===rackId)!.mesh;
  world.registerAgent(vesselAgentDef(id,[0,0,0],visibleSolids(utensil)));
  world.registerAgent(vesselAgentDef(rackId,[0,0,0],visibleSolids(rack)));
  world.detachVessel(rackId,kitchenLocalPoseFromThreeMatrix(rack.matrixWorld));
  const supports=(tool:string,worker:string,fixture:string)=>{
    const body=tool===id?utensil:hotel;
    return worker===a.worker&&Boolean(world.restingSupport(tool,kitchenLocalPoseFromThreeMatrix(body.matrixWorld),
      fixture===stations.pass.fixture?tableId:fixture,.002,.88));
  };
  for(let i=0;i<limit;i++){
    p.update(b);
    const plan=p.tools.plan(b,a)!;
    keys.add(plan.key);
    if(last!==plan.key){
      if(plan.key.includes("/lift-cut/")){
        expect(p.tools.cutting).toBe(false);
        expect(p.cutContact(b)?.foodShapes).toEqual([8,9,10,11]);
        liftingEdge={rotation:p.knife.mesh.getWorldQuaternion(new Quaternion()),bellyY:p.knife.socketWorld("blade_belly",new Vector3()).y};
      }
      if(liftingEdge&&plan.key.includes("/return/")){
        expect(p.cutContact(b)).toBeNull();
        expect(p.knife.socketWorld("blade_belly",new Vector3()).y-liftingEdge.bellyY).toBeGreaterThan(0.07);
        expect(p.knife.mesh.getWorldQuaternion(new Quaternion()).angleTo(liftingEdge.rotation)).toBeLessThan(0.001);
      }
      if(liftingEdge&&plan.key.includes("/reseat/"))
        expect(p.knife.mesh.getWorldQuaternion(new Quaternion()).angleTo(parkedRotation)).toBeLessThan(0.021);
      const d=stations[a.station], n=[Math.cos(d.yaw),Math.sin(d.yaw)];
      // The wrist sweeps across the bowl as each macaroni share leaves
      // the cup. Use the planned stance at the pass, as MealWorkcell does,
      // so each revision of that stroke doesn't move the cook's feet.
      const centre=a.id==="serve"?plan.stancePoint:plan.target;
      const goal={x:centre.x-0.36*n[0]!,y:-centre.z-0.36*n[1]!,yaw:d.yaw};
      actor.dispatch({staff_id:a.worker,seq:++seq,preset:"p50",...(last?{}:{at:goal}),goal,activity:"prep",
        gesture:plan.gesture,work_point:{x:plan.target.x,y:-plan.target.z,z:plan.target.y},
        preserve_work_grip:plan.preserveGripDuringWalk,
        walk_facing_rad:plan.leftTarget?d.yaw:undefined,
        left_work_point:plan.leftTarget?{x:plan.leftTarget.x,y:-plan.leftTarget.z,z:plan.leftTarget.y}:undefined});
      last=plan.key;
    }
    const motions=actor.propose(dt),prop=p.physical(b,motions).find(s=>s.id===plan.toolId)!;
    if(prop.holder)heldOnce=true;
    else if(heldOnce)released=true;
    if(prop.motion) {
      // At one actual pickup, replay a fully rejected sweep: no passage of time or food is credited.
      if(!blockedChecked){
        const at=prop.mesh.getWorldPosition(new Vector3());
        const portions=b.portionsServed("broccoli")+b.portionsServed("soup")+b.portionsServed("pasta");
        p.accept(prop.id,interpolatePose(prop.motion,0));actor.commitFraction(a.worker,0);
        expect(prop.mesh.getWorldPosition(new Vector3()).distanceTo(at)).toBeLessThan(1e-8);
        expect(b.portionsServed("broccoli")+b.portionsServed("soup")+b.portionsServed("pasta")).toBe(portions);
        blockedChecked=true;continue;
      }
      if(plan.key.includes("/reseat/")&&!rackHoverChecked) {
        // Four millimetres is inside the wrist's alignment tolerance but
        // outside the load-bearing contact skin of the original rack.
        const hover=plan.target.y+.004,from=prop.motion.from.p[2],to=prop.motion.to.p[2];
        if(from>hover&&to<=hover) {
          const fraction=(from-hover)/(from-to);
          p.accept(id,interpolatePose(prop.motion,fraction));actor.commitFraction(a.worker,fraction);
          expect(utensil.getWorldPosition(new Vector3()).distanceTo(plan.target)).toBeLessThan(.006);
          expect(supports(id,a.worker,"vessel:"+rackId)).toBe(false);
          expect(p.tools.observe(b,a,actor.frames()[0]!,bladeTouch,supports)).toBe(false);
          expect(p.tools.plan(b,a)?.held).toBe(true);
          rackHoverChecked=true;continue;
        }
      }
      if(plan.key.startsWith("soup-pan/seat/")&&!hoverChecked) {
        const floor=stations.pass.work[2],hover=floor+0.010;
        const fromZ=prop.motion.from.p[2],toZ=prop.motion.to.p[2];
        if(fromZ>=hover&&toZ<hover) {
          // Clip the real lowering motion while the empty hotel pan is still
          // 10 mm above the support. Both hands must keep it until it seats.
          const fraction=(fromZ-hover)/(fromZ-toZ);
          p.accept(prop.id,interpolatePose(prop.motion,fraction));
          actor.commitFraction(a.worker,fraction);
          expect(supports("soup-pan",a.worker,stations.pass.fixture)).toBe(false);
          expect(p.tools.observe(b,a,actor.frames()[0]!,undefined,supports)).toBe(false);
          expect(p.tools.plan(b,a)?.held).toBe(true);
          expect(prop.mesh.getWorldPosition(new Vector3()).y-floor).toBeCloseTo(0.010,8);
          hoverChecked=true;continue;
        }
      }
      p.accept(prop.id,prop.motion.to);
    }
    actor.commitFraction(a.worker,1);
    const f=actor.frames()[0]!,before=b.portionsServed("soup")+b.portionsServed("pasta")+b.portionsServed("broccoli");
    const ready=p.tools.observe(b,a,f,bladeTouch,supports)===true;
    if(plan.key.startsWith("soup-pan/withdraw/")&&!p.tools.pan){
      // The cook can go back to the rack only once *both* actual hand sockets
      // are above the rim and back on its aisle side.
      const pan=p.cargo.get("soup-pan")!,grips=new HotPanCarry(pan,"serve").grips();
      const finish=p.tools.plan(b,a)!;
      expect(finish.held).toBe(false);
      expect(finish.target.distanceTo(plan.target)).toBeLessThan(.001);
      expect(finish.leftTarget!.distanceTo(plan.leftTarget!)).toBeLessThan(.001);
      const towardAisle=new Vector3(-1,0,0).applyQuaternion(pan.getWorldQuaternion(new Quaternion()));
      for(const [site, socket] of [[grips.left,f.sockets.grip_L],[grips.right,f.sockets.pinch_grip_R]] as const){
        const moved=new Vector3(socket[0],socket[2],-socket[1]).sub(site);
        expect(moved.y).toBeGreaterThan(0.12);
        expect(moved.dot(towardAisle)).toBeGreaterThan(0.16);
      }
      flangesCleared=true;
    }
    if(plan.key.includes("/scoop/")&&p.tools.plan(b,a)?.key.includes("/lift-scoop/")){
      const c=plan.key.split("/")[2];
      if(c==="soup"||c==="pasta"){
        const pan=p.cargo.get(c==="soup"?"soup-pan":"pasta-pan")!;
        const surface=pan.getObjectByName(c+"-serving-surface")!.localToWorld(new Vector3(0,0.002,0)).y;
        const base=pan.getWorldPosition(new Vector3()).y+0.003;
        const bottom=new Box3().setFromObject(prop.mesh,true).min.y;
        expect(bottom).toBeGreaterThanOrEqual(base-0.00101);expect(bottom).toBeLessThanOrEqual(surface+0.00201);
      }
    }
    if(a.id==="knife"&&ready&&plan.key.includes("/work/")&&!frozenCutChecked){
      // Redisplaying the same accepted frame after a completely clipped sweep cannot keep feeding the prep clock.
      expect(p.tools.observe(b,a,f)).toBe(false);frozenCutChecked=true;
    }
    if(i===limit-1)receipt=JSON.stringify({key:plan.key,phase:f.phase,hand:f.sockets.pinch_grip_R,target:plan.target.toArray(),
      left:f.sockets.grip_L,leftTarget:plan.leftTarget?.toArray(),acceptedPosition:prop.mesh.getWorldPosition(new Vector3()).toArray(),
      rim:prop.mesh.getObjectByName("pour_target")?.getWorldPosition(new Vector3()).toArray(),temperatures:[b.soup.temperatureC,b.pasta.temperatureC,b.side.temperatureC],
      portions:[b.portionsServed("soup"),b.portionsServed("pasta"),b.portionsServed("broccoli")],soupAtPass:b.soupAtPass,pastaAtPass:b.pastaAtPass,
      serving:b.familySoup.map(d=>d.contentsKg),remainingSoupKg:b.soup.contentsKg,recent:[...keys].slice(-5)});
    const after=b.portionsServed("soup")+b.portionsServed("pasta")+b.portionsServed("broccoli");
    if(after>before){
      const at=prop.id==="soup-pan"?p.tools.soup.lastLanding!.clone():prop.mesh.getObjectByName("pour_target")!.getWorldPosition(new Vector3());
      poses.set(plan.key.split("@")[0]!,at);
      const component=plan.key.split("/")[2]!;
      const family=Math.floor((b.portionsServed(component as "soup"|"pasta"|"broccoli")-1)/5);
      const landedC=component==="broccoli"?b.side.temperatureC:
        (component==="soup"?b.familySoup:b.familyPasta)[family]!.temperatureC;
      minPourC=Math.min(minPourC,landedC);
    }
    if(ready&&plan.key.includes("/work/"))anyContact=true;
    if(runClock||a.id==="knife"){
      const joules=electricity();
      b.advance(dt,[{id:a.worker,role:"cook",position:[f.root.x,f.root.y],atDock:()=>f.phase==="working",handReady:()=>ready}],
        a.id==="serve"?"measured":"recipe");
      peakW=Math.max(peakW,(electricity()-joules)/dt);
      if(b.completed.has(a.id)&&released)break;
    }else if(ready&&released&&p.tools.plan(b,a)?.key.includes("/done/"))break;
  }
  const supported=a.id==="serve"&&supports("soup-pan",a.worker,stations.pass.fixture);
  const onRack=supports(id,a.worker,"vessel:"+rackId);
  p.root.removeFromParent();
  return {keys:[...keys],anyContact,released,heldOnce,blockedChecked,frozenCutChecked,flangesCleared,hoverChecked,rackHoverChecked,onRack,supported,poses,receipt,peakW,minPourC,elapsed:b.elapsedS-start};
}

test("real knife must be picked up from the board, meet the actual carrot and return to support before hand contact clears",async()=>{
  const {b,a}=atJob("knife"),p=await props();
  const result=perform(b,a,p,11000);
  expect([...new Set(result.keys.map(k=>k.split("/")[1]))]).toEqual(["pickup","lift","over-board","work","lift-cut","return","reseat","clear","done"]);
  expect(result.anyContact).toBe(true);expect(result.heldOnce).toBe(true);expect(result.released).toBe(true);
  expect(result.blockedChecked).toBe(true);expect(result.frozenCutChecked).toBe(true);
  expect(result.rackHoverChecked).toBe(true);
  const parked=p.physical(b).find(v=>v.id==="prep-knife")!;
  expect(parked.holder).toBeNull();
  const bottom=new Box3().setFromObject(parked.mesh,true).min.y;
  const table=raw.fixtures.find((f:{fixture_id:string})=>f.fixture_id==="preptable-prep-3").world_aabb_m;
  expect(bottom-table.max_m[2]).toBeCloseTo(0.235,3);
  const rail=p.physical(b).find(p=>p.id==="prep-knife-rest")!.mesh;
  expect(rail.getObjectByName("magnetic blade rail")).toBeDefined();
  expect(new Box3().setFromObject(rail,true).min.y).toBeCloseTo(table.max_m[2],5);
});

test("a denied blade contact cannot earn chop time even when the edge is moving through its geometric target",async()=>{
  const {b,a}=atJob("knife"),p=await props();
  expect(p.cutContact(b)).toBeNull();
  const result=perform(b,a,p,360,false,false);
  expect(result.keys.some(k=>k.includes("/work/"))).toBe(true);
  expect(result.anyContact).toBe(false);expect(a.progress).toBe(0);
  const cut=p.cutContact(b)!;
  expect(cut.bladeShapes).toHaveLength(1);expect(cut.foodShapes).toHaveLength(4);
  expect(cut.depthM).toBeCloseTo(0.028,8);
  expect(cut.foodShapes).toEqual([8,9,10,11]);
  const held=b.lots.produce.holder;b.lots.produce.holder="other-handler";
  expect(p.cutContact(b)).toBeNull();b.lots.produce.holder=held;
});

test("one cook visibly portions all 25 guests from the actual soup and pasta pans before releasing the serving utensil",async()=>{
  const {b,a}=atJob("serve"),p=await props();
  const result=perform(b,a,p,26000,true);
  expect(result.poses.size,result.receipt).toBe(50);
  const plated=[...result.poses.keys()].map(key=>key.split("/")[2]);
  expect(plated.slice(0,25)).toEqual(Array(25).fill("pasta"));
  expect(plated.slice(25)).toEqual(Array(25).fill("soup"));
  expect(result.released,result.receipt).toBe(true);expect(b.completed.has("serve"),result.receipt).toBe(true);
  expect(result.flangesCleared,result.receipt).toBe(true);
  expect(result.hoverChecked,result.receipt).toBe(true);
  expect(result.rackHoverChecked,result.receipt).toBe(true);
  expect(result.onRack,result.receipt).toBe(true);
  expect(p.physical(b).find(v=>v.id==="service-ladle")!.holder).toBeNull();
  expect(b.portionsServed("soup")).toBe(25);expect(b.portionsServed("pasta")).toBe(25);
  expect(b.dishes).toHaveLength(5);
  expect(b.soup.contentsKg).toBeLessThan(1e-8);
  expect(b.soupAtPass.spilledKg).toBe(0);
  expect(b.pastaAtPass?.spilledKg).toBe(0);
  for(const bowl of b.familySoup)expect(bowl.contentsKg).toBeCloseTo(5*b.soupAtPass.kgPerGuest,7);
  expect(result.minPourC).toBeGreaterThanOrEqual(60);expect(result.peakW).toBeGreaterThan(0);
  expect(result.peakW).toBeLessThanOrEqual(servingShelf.ratedW*servingShelf.transferEfficiency+1e-6);
  p.update(b);
  for(const c of ["soup","pasta"] as const){
    const empty=p.physical(b).find(n=>n.id===c+"-pan")!;
    expect(empty.mesh.visible).toBe(true);expect(empty.mesh.getObjectByName(c+"-serving-surface")!.visible).toBe(false);
    if(c==="soup")expect(result.supported).toBe(true);
    else expect(empty.mesh.getWorldPosition(new Vector3()).y).toBeCloseTo(stations.pass.work[2]+0.004,5);
  }
},180_000);

test("the actual ladle portions all 25 broccoli servings onto five dishes while the pan empties on the energized shelf",async()=>{
  const {b,a}=atJob("broccoli-serve"),p=await props();
  const result=perform(b,a,p,23000,true);expect(result.poses.size,result.receipt).toBe(25);
  expect(result.released).toBe(true);expect(b.side.finished).toBe(true);
  expect(result.minPourC).toBeGreaterThanOrEqual((135-32)*5/9);
  expect(result.peakW).toBeLessThanOrEqual(servingShelf.ratedW*servingShelf.transferEfficiency+1e-6);
  p.update(b);const empty=p.physical(b).find(v=>v.id==="side-pan")!;
  expect(empty.mesh.visible).toBe(true);expect(empty.mesh.getObjectByName("hotel-pan")!.visible).toBe(true);
  for(const id of ["crowns","lower-crowns","stems","buds"])expect((empty.mesh.getObjectByName(id) as InstancedMesh).count).toBe(0);
  expect(b.side.dishes.map(d=>d.portions)).toEqual([5,5,5,5,5]);expect(b.side.massBalance().residualKg).toBeCloseTo(0,10);
},25_000);

test("a genuine final scoop for each soup component goes to the fifth bowl; its empty neighbors and reset retain real ceramic surfaces",async()=>{
  const {b,a}=atJob("serve"),p=await props();
  p.update(b);
  const before=p.physical(b).filter(x=>x.id.startsWith("service-bowl-"));
  expect(before.length).toBe(5);expect(before.every(v=>v.mesh.getObjectByName("soup-in-bowl")?.visible===false)).toBe(true);
  for(const component of ["soup","pasta"] as const)for(let i=0;i<24;i++)expect(b.servePortion(component,i)).toBe(true);
  const lastMass=b.dishes[4]!.soupKg+b.dishes[4]!.pastaKg;
  const lastPastaKg=b.dishes[4]!.pastaKg;
  const result=perform(b,a,p,2700);
  expect(result.heldOnce).toBe(true);expect(result.released,result.receipt).toBe(true);
  expect([...result.poses.keys()].sort(),result.receipt).toEqual(["service-ladle/pour/pasta/24","soup-pan/pour/soup/24"]);
  expect(b.portionsServed("soup")).toBe(25);expect(b.portionsServed("pasta")).toBe(25);
  expect(b.dishes[4]!.soupKg+b.dishes[4]!.pastaKg).toBeGreaterThan(lastMass);
  p.update(b);
  for(const [family,d] of before.entries()){
    expect(d.mesh.getObjectByName("soup-in-bowl")!.visible).toBe(true);
    expect((d.mesh.getObjectByName("pasta-in-bowl") as InstancedMesh).count).toBe(family===4?20:25);
  }
  // The first 24 shares were opening inventory. The last share is depicted by
  // the individual cooked elbows that actually landed in the fifth ceramic bowl.
  const serving=p.tools.pasta.reading(24);
  expect(serving.settledKgByBowl.slice(0,4)).toEqual([0,0,0,0]);
  expect(serving.settledKgByBowl[4]).toBeCloseTo(b.dishes[4]!.pastaKg-lastPastaKg,8);
  expect(serving.settledKgByBowl[4]).toBeGreaterThan(0);
  expect(serving.heldKg+serving.airborneKg+serving.spilledKg).toBe(0);
  expect((p.tools.pasta.root.getObjectByName("cooked macaroni at the family bowls") as InstancedMesh).count).toBeGreaterThan(0);
  p.reset();p.update(new KitchenMealService(stations,lab,"human","minestrone"));
  expect(before.every(v=>v.mesh.getObjectByName("soup-in-bowl")?.visible===false)).toBe(true);
});

test("each actual half-cup of broccoli changes the family bowl mesh; the last supported scoop cannot credit an additional portion",async()=>{
  const {b,a}=atJob("broccoli-serve"),p=await props();p.update(b);
  const bowls=p.physical(b).filter(v=>v.id.startsWith("broccoli-bowl-"));
  expect(bowls.length).toBe(5);expect(bowls.every(v=>v.mesh.userData.portions===0)).toBe(true);
  for(let i=0;i<24;i++)expect(b.servePortion("broccoli",i)).toBe(true);
  p.update(b);expect(bowls.map(v=>v.mesh.userData.portions)).toEqual([5,5,5,5,4]);
  const result=perform(b,a,p,2000);
  expect(result.released).toBe(true);expect(result.poses.size).toBe(1);
  expect(b.servePortion("broccoli",24)).toBe(false);p.update(b);
  expect(bowls.every(v=>v.mesh.userData.portions===5)).toBe(true);
  expect(b.side.panKg).toBe(0);expect(Math.abs(b.side.massBalance().residualKg)).toBeLessThan(1e-12);
  // Check a sphere at the empty dish's rim center in the actual contact kernel.
  const empty=new KitchenMealService(stations,lab,"human","soup-and-broccoli");p.update(empty);
  const shell=bowls[0]!.mesh,centre=shell.localToWorld(new Vector3(0,0.048,0));
  const gap=Math.min(...(shell.userData.contactShapes as SolidShape[]).map(s=>solidGap(s,kitchenLocalPoseFromThreeMatrix(shell.matrixWorld),
    {kind:"sphere",c:[centre.x,-centre.z,centre.y],r:0.022},null).gap));
  expect(gap).toBeGreaterThan(0.009);
});

for (const [clock, hz] of [["service", 30], ["camera", 32]] as const) {
  test(`the P05 cook serves all five bowls from cold storage and returns the ladle at ${hz} Hz`, async () => {
    const {stdout, stderr} = await promisify(execFile)(process.execPath, [
      "--smol", new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
      "--mode", "one-cook", "--prep-preset", "p05", "--opening", "storage", "--menu", "minestrone",
      "--clock", clock, "--record", "--check-torso-clearance", "--complete",
      "--seconds", "6500", "--stall-s", "120", "--interval", "8",
    ], {timeout: 900000, maxBuffer: 16 * 1024 * 1024});
    if (stderr) console.error(stderr);
    const rows = stdout.trimEnd().split("\n").map(line => JSON.parse(line));
    const shift = rows.at(-1);
    const cook = shift.staffBalance["chef-prep"];
    expect(cook.preset).toBe("p05");
    expect(shift.mechanicsStepS).toBeCloseTo(1 / hz, 10);
    expect(shift.jobs).toHaveLength(20);
    expect(new Set(shift.jobs).size).toBe(20);
    expect(shift.jobs.slice(-2)).toEqual(["soup-pass", "serve"]);
    // The first pasta stroke used to stop on the soup pan. Both steel
    // pans stay at the pass until the ladle is seated back on its rest
    // and the cook can use two hands to tip the last soup into the bowls.
    expect(rows.some(r => r.portions?.pasta > 0 && r.portions.soup === 0)).toBe(true);
    const tipping = rows.find(r => r.servingHotel?.held);
    expect(tipping?.portions.pasta).toBe(25);
    expect(tipping.releases).toContainEqual(expect.objectContaining({id: "chef-prep", object: "service-ladle"}));
    expect(shift.portions).toEqual({pasta: 25, soup: 25, broccoli: 0});
    expect(shift.served).toHaveLength(5);
    const soup = shift.servingSoup;
    for (const bowl of shift.served) {
      expect(bowl.pastaKg).toBeGreaterThan(0);
      expect(Math.abs(bowl.soupKg - 5 * soup.kgPerGuest)).toBeLessThanOrEqual(1e-8);
    }
    expect(soup.tippedKg).toBeGreaterThan(0);
    expect(soup.landedKg).toBeCloseTo(shift.soupTransfer.depositedKg, 7);
    expect(soup.heldKg + soup.airborneKg).toBeLessThan(1e-8);
    expect(soup.spilledKg).toBe(0);
    expect(shift.carriedSoupSpilledKg).toBe(0);
    for (const id of ["soup-pan", "service-ladle"]) {
      const held = cook.heldProps[id];
      expect(held.heldTicks).toBeGreaterThan(0);
      expect(held.overlappingTicks).toBe(0);
      expect(held.closest.gapM).toBeGreaterThan(0);
    }
  }, 930000);

  test(`loaded Optimus clears the cooler, seats the tray and releases the rinse paddle after washing at ${hz} Hz`, async () => {
    // In the original shift the knee hit the floor at 62.77 s. An upright robot
    // still stuck at the shelf is also a failure, so follow the accepted tray.
    const {stdout, stderr} = await promisify(execFile)(process.execPath, [
      new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname,
      "--mode", "hybrid", "--opening", "storage", "--menu", "minestrone",
      "--physics", "world", "--read-delay", "0", "--clock", clock, "--record",
      "--job", "wash", "--seconds", "315", "--interval", "4",
    ], {timeout: 720000, maxBuffer: 16 * 1024 * 1024});
    if (stderr) console.error(stderr);
    const rows = stdout.trimEnd().split("\n").map(line => JSON.parse(line));
    expect(rows.filter(r => r.fall)).toHaveLength(0);
    const shift = rows.find(r => r.mechanicsStepS !== undefined);
    expect(shift?.mechanicsStepS).toBeCloseTo(1 / hz, 10);
    expect(shift?.elapsed).toBeGreaterThanOrEqual(66);
    expect(shift.physics).toBe("world");
    expect(shift.readDelayTicks).toBe(0);
    expect(shift.world.falls).toEqual([]);
    expect(shift.world.fallenAtEnd).toEqual([]);
    expect(shift.world.suspendedChecks).toEqual({});
    const samples = rows.filter(r => Array.isArray(r.assign));
    const produce = (r: typeof samples[number]) =>
      r.assign.find((job: MealAssignment) => job.worker === "optimus-01" && job.id === "produce");
    expect(samples.some(r => produce(r)?.phase === "collect" && produce(r)?.station === "cooler")).toBe(true);
    const crossing = samples.find(r => r.t > 62.77);
    expect(crossing.t).toBeLessThanOrEqual(68);
    expect(samples.at(-1).falls).toBe(0);
    expect(samples.at(-1).fallen).toEqual([]);
    const delivery = produce(crossing);
    expect(delivery).toMatchObject({phase:"deliver", station:"sink", withdraw:1});
    const [x,y,z] = delivery.cargoMotion.from.p;
    const [sx,sy] = stations.cooler.work;
    expect(Math.hypot(x-sx,y-sy)).toBeGreaterThan(2);
    expect(z).toBeGreaterThan(.7);
    // A contact while lowering is insufficient. The runner follows the tray until
    // the opened hand has withdrawn and the drainboard alone supports the load.
    const trip = shift.produceTrip;
    expect(trip.carrier).toBe("optimus-01");
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.opposedTicks).toBe(trip.heldTicks);
    expect(trip.grasp.enforced).toBe(true);
    expect(trip.grasp.overlapTicks).toMatchObject({forbidden: 0, "past-give": 0});
    expect(trip.armFrames).toBe(shift.ticks);
    expect(trip.minArmChestGapM).toBeGreaterThanOrEqual(0);
    expect(trip.minSinkGapM).toBeGreaterThanOrEqual(-1e-6);
    expect(trip.minSinkGapM).toBeLessThanOrEqual(.002);
    expect(trip.waitedBesideTray).toBe(true);
    expect(trip.departureGapM).toBeGreaterThanOrEqual(.055 / 2);
    expect(trip.minRetreatGapM).toBeGreaterThanOrEqual(-1e-6);
    expect(trip.minRetreatGapM).toBeLessThanOrEqual(trip.departureGapM);
    expect(trip.clearRetreatM).toBeGreaterThan(.20);
    expect(trip.sinkSupport.normalZ).toBeGreaterThanOrEqual(.88);
    expect(Math.abs(trip.sinkSupport.gapM)).toBeLessThanOrEqual(.002);
    expect(shift.history.filter((job: MealAssignment) => job.id === "produce")).toEqual([
      expect.objectContaining({worker: trip.carrier}),
    ]);
    const rinse = shift.rinse;
    expect(rinse.worker).toBe(trip.carrier);
    expect(rinse.grasp.enforced).toBe(true);
    expect(rinse.grasp.overlapTicks).toMatchObject({forbidden: 0, "past-give": 0});
    expect(rinse.grasp.overlapTicks["pad-on-handle"]).toBeGreaterThan(0);
    expect(rinse.supported && rinse.returned).toBe(true);
    expect(rinse.foodRays).toBeGreaterThan(0);
    expect(rinse.foodRays + rinse.boardRays).toBe(7);
    expect(rinse.peakCompressionM).toBeGreaterThan(0);
    expect(rinse.peakAngleRad).toBeGreaterThan(0);
    expect(rinse.wetTicks).toBeGreaterThanOrEqual(90 * hz);
    expect(rinse.exposureS).toBeCloseTo(90, 7);
    console.info({hz, t:shift.elapsed, heldTicks:trip.heldTicks, support:trip.sinkSupport,
      armGapM:trip.minArmChestGapM, sinkGapM:trip.minSinkGapM, retreatM:trip.clearRetreatM, rinse});
  }, 740000);
}

test("both cooler parcels clear the surveyed open portal and remain supported; the ladle stays inside the pass table",async()=>{
  const b=new KitchenMealService(stations,lab,"hybrid","soup-and-broccoli"),p=await props();p.update(b);
  const model=(await new GLTFLoader().parseAsync(await Bun.file(new URL("assets/commissary_catering_3200.glb",dir)).arrayBuffer(),"")).scene;
  const cold=raw.fixtures.find((f:{fixture_id:string})=>f.fixture_id===stations.cooler.fixture);
  const leaf=model.getObjectByName(cold.joints[0].node_name)!,door=new ColdStockDoor(cold,leaf);
  const veg=p.cargo.get("produce")!,lemons=p.cargo.get("side-lemons")!,shelf=p.physical(b).find(x=>x.id==="cooler-shelf")!.mesh;
  const position=veg.getWorldPosition(new Vector3()), citrus=lemons.getWorldPosition(new Vector3());
  expect(-position.z).toBeCloseTo(stations.cooler.work[1],6);
  expect(position.x-citrus.x).toBeCloseTo(.174,6);
  expect(citrus.z-position.z).toBeCloseTo(.440,6);
  const vegBox=new Box3().setFromObject(veg,true),caddyBox=new Box3().setFromObject(lemons,true);
  // Separation perpendicular to withdrawal is maintained along the entire straight pull.
  expect(Math.max(vegBox.min.z-caddyBox.max.z,caddyBox.min.z-vegBox.max.z)).toBeGreaterThan(0.10);
  const producePose = kitchenLocalPoseFromThreeMatrix(veg.matrixWorld);
  const caddyPose = kitchenLocalPoseFromThreeMatrix(lemons.matrixWorld);
  const produceParts = visibleSolids(veg), caddyParts = visibleSolids(lemons);
  const parcelGap = (pose: RigidPose) => Math.min(...produceParts.flatMap(a =>
    caddyParts.map(b => solidGap(a, producePose, b, pose).gap)));
  expect(parcelGap(caddyPose)).toBeGreaterThan(.09);
  // Moving the loaded caddy inward on the same shelf drives steel into the other parcel.
  const crowded: RigidPose = {...caddyPose, p: [caddyPose.p[0], caddyPose.p[1] + .16, caddyPose.p[2]]};
  expect(parcelGap(crowded)).toBeLessThan(0);
  const deck = new Box3().setFromObject(shelf.children[0]!, true);
  const doorSolids = visibleSolids(leaf), doorPose = kitchenLocalPoseFromThreeMatrix(leaf.matrixWorld);
  expect(doorSolids.length).toBeGreaterThan(0);
  for (const [part, clearance] of [[veg, .007], [lemons, .100], [shelf, .019]] as const) {
    const surfaces = visibleSolids(part), at = kitchenLocalPoseFromThreeMatrix(part.matrixWorld);
    const gap = Math.min(...surfaces.flatMap(a => doorSolids.map(b => solidGap(a, at, b, doorPose).gap)));
    expect(gap).toBeGreaterThan(clearance);
  }
  for(const c of [veg,lemons]){
    const box = new Box3().setFromObject(c, true);
    expect(box.min.y).toBeCloseTo(deck.max.y, 7);
    const centre = c.getWorldPosition(new Vector3());
    if (c === veg) {
      b.lots.produce.holder = "weighing";
      centre.copy(p.loadFor(b, "weighing")!.centre);
      b.lots.produce.holder = null;
    }
    const margin = Math.min(centre.x-deck.min.x, deck.max.x-centre.x, centre.z-deck.min.z, deck.max.z-centre.z);
    expect(margin).toBeGreaterThan(.065);
    expect(door.canWithdraw(c)).toBe(false);
  }
  leaf.rotation.y=-1.91;leaf.position.y+=0.024*1.91/Math.PI;
  expect(door.canWithdraw(veg)).toBe(true);expect(door.canWithdraw(lemons)).toBe(true);
  const pass=raw.fixtures.find((f:{fixture_id:string})=>f.fixture_id===stations.pass.fixture).world_aabb_m;
  for(const obj of [p.physical(b).find(x=>x.id==="service-ladle-rest")!.mesh,
    p.physical(b).find(x=>x.id==="service-ladle")!.mesh,p.root.getObjectByName(servingShelf.model)!]){
    const box=new Box3().setFromObject(obj,true);
    expect(box.min.x).toBeGreaterThanOrEqual(pass.min_m[0]-0.001);expect(box.max.x).toBeLessThanOrEqual(pass.max_m[0]+0.001);
    expect(-box.max.z).toBeGreaterThanOrEqual(pass.min_m[1]-0.001);expect(-box.min.z).toBeLessThanOrEqual(pass.max_m[1]+0.001);
  }
});

test("the raw soup transfer balances both long GN flanges and lifts its stock only after the cook grasps them",async()=>{
  const {b,a}=atJob("soup-pass"),p=await props(),staff=new KitchenStaffCrew(rig);
  p.update(b);
  const plan=p.soupPassPlan(b,a)!,d=stations.soup,centre=plan.stancePoint;
  const goal={x:centre.x-0.36*Math.cos(d.yaw),y:-centre.z-0.36*Math.sin(d.yaw),yaw:d.yaw};
  const coordinate=(v:Vector3)=>({x:v.x,y:-v.z,z:v.y});
  const dispatch=(seq:number,r:Vector3,l:Vector3)=>staff.dispatch({staff_id:a.worker,seq,preset:"p50",
    ...(seq===1?{at:goal}:{}),goal,activity:"prep",gesture:"touch",work_point:coordinate(r),left_work_point:coordinate(l)});
  const worker:MealWorker={id:a.worker,role:"cook",position:[goal.x,goal.y],atDock:()=>true,handReady:()=>p.hotPan.atGrip(staff.frames()[0]!)};
  const tick=()=>{
    const motion=staff.propose(1/30),pan=p.physical(b,motion).find(o=>o.id==="soup-pan")!;
    if(pan.motion)p.accept("soup-pan",pan.motion.to);
    staff.commitFraction(a.worker,1);
    if(a.phase==="collect")b.advance(1/30,[worker],"measured");
  };
  expect(plan.target.distanceTo(plan.leftTarget)).toBeCloseTo(Math.hypot(0.249,0.190),7);
  expect(plan.target).toEqual(p.targetFor(b,a,new Vector3(),"cook"));
  dispatch(1,plan.target,plan.leftTarget.clone().add(new Vector3(0,0.05,0)));
  for(let i=0;i<330;i++)tick();
  expect(a.phase).toBe("collect");expect(b.lots["soup-pan"].holder).toBeNull();
  dispatch(2,plan.target,plan.leftTarget);
  for(let i=0;i<360;i++)tick();
  expect(a.phase).toBe("deliver");expect(b.lots["soup-pan"].holder).toBe(a.worker);
  const before=p.cargo.get("soup-pan")!.getWorldPosition(new Vector3()),lift=new Vector3(0,0.065,0);
  dispatch(3,plan.target.clone().add(lift),plan.leftTarget.clone().add(lift));
  for(let i=0;i<45;i++)tick();
  expect(p.cargo.get("soup-pan")!.getWorldPosition(new Vector3()).y-before.y).toBeCloseTo(0.065,3);
  expect(p.hotPan.atGrip(staff.frames()[0]!)).toBe(true);
  const seat=p.soupPassPlan(b,a)!;
  expect(seat.held).toBe(true);expect(seat.preserveGripDuringWalk).toBe(true);
  expect(seat.target.y).toBeCloseTo(stations.pass.work[2]+0.004+0.098,6);
  expect(seat.leftTarget.distanceTo(seat.target)).toBeCloseTo(Math.hypot(0.249,0.190),7);
});

test("both loaded range pans use the complete CAD footprint and the food plus pan tare", async () => {
  const cookware = await props();
  const { b } = atJob("pasta-pass");
  for (const id of ["pasta-pan", "soup-pan"] as const) {
    const lot = b.lots[id], hotel = cookware.cargo.get(id)!;
    lot.holder = "working-cook";
    const load = cookware.loadFor(b, lot.holder);
    expect(load?.kg).toBeCloseTo(lot.kg + 0.82, 10);
    const unposed = hotel.clone(true);
    unposed.position.set(0, 0, 0);
    unposed.quaternion.identity();
    unposed.updateMatrixWorld(true);
    const size = new Box3().setFromObject(unposed, true).getSize(new Vector3());
    expect(load?.size_m).toEqual([size.z, size.x, size.y]);
    if (id === "soup-pan") expect(size.x).toBeCloseTo(0.325, 7);
    else expect(size.x).toBeGreaterThan(0.325);
    expect(size.z).toBeGreaterThanOrEqual(0.2649);
    expect(load?.centre.distanceTo(hotel.localToWorld(new Vector3(0, 0.054, 0)))).toBeLessThan(1e-7);
    lot.holder = null;
    expect(cookware.loadFor(b, "working-cook")).toBeNull();
  }
});

test("a tray that rests on steel may settle in yaw; its actual height, tilt or an 81-mm sideways miss can still refuse deposition",async()=>{
  const {b,a}=atJob("produce"),p=await props();p.update(b);
  const assignment:MealAssignment={...a,phase:"deliver",station:"sink"};
  const [socketX,socketY,weld]=stations.sink.work,x=socketX-.0075,y=socketY-.035;
  const z=weld+.00673575,q:[number,number,number,number]=[0,0,Math.sin(0.55),Math.cos(0.55)];
  p.accept("produce",{p:[x-0.041,y-0.034,z+0.000375],q});
  expect(p.nearSeat(b,assignment)).toBe(true);
  expect(p.seatDelta(b,assignment,new Vector3())!.toArray()).toEqual([
    expect.closeTo(0.041,7),expect.closeTo(0.003625,7),expect.closeTo(-0.034,7)]);
  const bar=p.cargo.get("produce")!.getObjectByName("meal_grip")!.getWorldPosition(new Vector3());
  expect(p.cargoGripWorld("produce",new Vector3())!.distanceTo(bar)).toBeLessThan(1e-9);
  for(const offset of [[0.081,0,0],[0,0,0.019]] as const){
    p.accept("produce",{p:[x+offset[0],y+offset[1],z+offset[2]],q});expect(p.nearSeat(b,assignment)).toBe(false);
  }
  p.accept("produce",{p:[x,y,z],q:[Math.sin(0.09),0,0,Math.cos(0.09)]});expect(p.nearSeat(b,assignment)).toBe(false);
});

test("measured washing needs a docked pressing hand, a released tray, indicated flow and exposure together", () => {
  const {b, a} = atJob("wash");
  const worker: MealWorker = {id: a.worker, role: "cook", position: stations.sink.approach,
    atDock: () => true, handReady: () => true};
  const advance = (flow?: number, hand = worker, coverage?: () => number) =>
    b.advance(.5, [hand], "measured", [], undefined, coverage, flow);
  const full = () => 1;
  expect(a.progress).toBe(0);
  advance(undefined, worker, full);
  expect(b.rinseValveOpen).toBe(false);
  expect(b.washingProduce).toBe(false);
  expect(a.progress).toBe(0);
  advance(0, worker, full);
  advance(1);
  advance(1, worker, () => 0);
  advance(1, {...worker, handReady: undefined}, full);
  advance(1, {...worker, handReady: () => false}, full);
  advance(1, {...worker, atDock: undefined}, full);
  advance(1, {...worker, atDock: () => false}, full);
  expect(a.progress).toBe(0);
  const tray = b.lots.produce;
  tray.holder = a.worker;
  advance(1, worker, full);
  tray.holder = null;
  tray.at = "cooler";
  advance(1, worker, full);
  tray.at = "sink";
  expect(a.progress).toBe(0);
  advance(.5, worker, () => .25);
  expect(a.progress).toBeCloseTo(.5 * .5 * .25, 10);
  expect(b.washingProduce).toBe(true);
  advance(undefined, worker, full);
  expect(a.progress).toBeCloseTo(.0625, 10);
  expect(b.rinseValveOpen).toBe(false);
  expect(b.washingProduce).toBe(false);
  b.advance(.5, [worker], "recipe");
  expect(a.progress).toBeCloseTo(.5625, 10);
});

test("with the cook at the lever, metered spray follows the tray to its outlet, the drainboard and the sink",async()=>{
  const {b,a}=atJob("wash"),p=await props();p.update(b);
  const load=async(path:string)=>(await new GLTFLoader().parseAsync(await Bun.file(new URL(path,dir)).arrayBuffer(),"")).scene;
  const model=await load("assets/commissary_catering_3200.glb");
  const {installEquipmentContacts}=await import(new URL("equipment.mjs",dir).href);
  const targets=installEquipmentContacts(model,raw,await load("fixtures/equipment_contacts.glb"));
  const steelSink=targets.get("veg-sink-prep-1__sink");
  p.rinse.fitSink(steelSink);
  const crew=new KitchenStaffCrew(rig),d=stations.sink,tray=p.cargo.get("produce")!,target=p.targetFor(b,a,new Vector3());
  const tool=p.physical(b).find(p=>p.id==="rinse-sprayer")!,spray=p.root.getObjectByName("rinse-water")!;
  const lever=tool.mesh.getObjectByName("rinse-trigger")!,head=p.rinse.head.getWorldPosition(new Vector3());
  expect(p.physical(b).find(p=>p.id==="rinse-supply")?.mesh.getObjectByName("spray rose")).toBe(p.rinse.head);
  expect(target.distanceTo(lever.getWorldPosition(new Vector3()))).toBeLessThan(1e-9);
  expect(new Box3().setFromObject(tray,true).distanceToPoint(target)).toBeGreaterThan(0.07);
  const veg=tray.getWorldPosition(new Vector3());expect(head.y-veg.y).toBeGreaterThan(0.25);
  const insert=new Box3().setFromObject(tray.getObjectByName("prep-board-insert")!,true);
  expect(head.x).toBeGreaterThan(insert.min.x);
  expect(head.x).toBeLessThan(insert.max.x);
  expect(head.z).toBeGreaterThan(insert.min.z);
  expect(head.z).toBeLessThan(insert.max.z);
  const strainer=p.root.getObjectByName("basin strainer")!.getWorldPosition(new Vector3());
  const sink=raw.fixtures.find((f:{fixture_id:string})=>f.fixture_id===d.fixture).pose;
  expect(strainer.x-sink.x_m).toBeCloseTo(.335,5);
  expect(-strainer.z-sink.y_m).toBeCloseTo(.335,5);
  expect(strainer.y).toBeCloseTo(.5884,5);
  expect(tray.getObjectByName("produce drain")).toBeDefined();expect(spray.visible).toBe(false);
  const goal={x:target.x-0.36*Math.cos(d.yaw),y:-target.z-0.36*Math.sin(d.yaw),yaw:d.yaw};
  crew.dispatch({staff_id:a.worker,seq:1,preset:"p50",at:goal,goal,activity:"prep",gesture:"touch",work_point:{x:target.x,y:-target.z,z:target.y}});
  function press(){
    crew.propose(1/30);crew.commitFraction(a.worker,1);
    const f=crew.frames()[0]!,hand=f.sockets.pinch_grip_R;
    const reached = f.phase === "working" && new Vector3(hand[0],hand[2],-hand[1]).distanceTo(target)<0.022;
    b.advance(1/30,[{id:a.worker,role:"cook",position:[f.root.x,f.root.y],atDock:()=>f.phase==="working",
      handReady:()=>reached}], "measured",[],undefined,()=>p.rinseCoverage(),reached ? 1 : 0);
    p.update(b);
  }
  for(let i=0;i<120&&!spray.visible;i++)press();
  expect(b.washingProduce).toBe(true);expect(spray.visible).toBe(true);expect(spray.children).toHaveLength(10);
  expect(p.rinseCoverage()).toBe(1);
  const seated=kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
  // At this longitudinal offset only the metal end of the pan is wet.
  p.accept("produce",{p:[seated.p[0]+.128,seated.p[1],seated.p[2]],q:seated.q});p.update(b);
  const dry = a.progress;
  expect(p.rinseCoverage()).toBe(0);
  press();
  expect(a.progress).toBe(dry);
  // Moving the tray across the jets leaves part of the insert exposed.
  p.accept("produce",{p:[seated.p[0],seated.p[1]+.065,seated.p[2]],q:seated.q});p.update(b);
  const fraction=p.rinseCoverage(),before=a.progress;
  expect(fraction).toBeGreaterThan(0);expect(fraction).toBeLessThan(1);
  press();expect(a.progress-before).toBeCloseTo(fraction/30,8);
  const progress=a.progress;
  // Move the real tray clear of the fixed rose while the same hand holds the valve.
  p.accept("produce",{p:[seated.p[0]+.38,seated.p[1],seated.p[2]],q:seated.q});p.update(b);
  press();expect(b.rinseValveOpen).toBe(true);expect(b.washingProduce).toBe(false);
  expect(p.rinseCoverage()).toBe(0);expect(a.progress).toBe(progress);
  // The centre stream ends on the first triangle of the formed steel below this rose.
  const endpoint=spray.children[6]!.localToWorld(new Vector3(0,.5,0));
  const ray=new Raycaster(head,new Vector3(0,-1,0),0,1);
  ray.layers.enableAll();
  const strike=ray.intersectObject(steelSink,true)[0]!;
  expect(endpoint.distanceTo(strike.point)).toBeLessThan(1e-7);
  expect(endpoint.x).toBeCloseTo(head.x,7);
  expect(endpoint.z).toBeCloseTo(head.z,7);
  expect(spray.children[7]!.visible).toBe(false);
  p.accept("produce",seated);p.update(b);press();
  expect(b.washingProduce).toBe(true);expect(a.progress).toBeGreaterThan(progress);
  b.advance(1/30,[{id:a.worker,role:"cook",position:[0,0],atDock:()=>true,handReady:()=>false}]);p.update(b);
  expect(b.washingProduce).toBe(false);expect(spray.visible).toBe(false);
});

test("the outboard rinse paddle clears the cold tray sweep that used to hit its knob", async () => {
  const p = await props(), tray = p.cargo.get("produce")!, trigger = p.rinse.trigger;
  // Accepted and requested tray poses from the stopped 30 Hz loaded approach.
  const from: RigidPose = {
    p: [2.1561040482, 18.7662669139, 1.0289851214],
    q: [-.0004045700, -.0003775833, .6966366439, .7174239194],
  };
  const to: RigidPose = {
    p: [2.1536333344, 18.7748001762, .9911978028],
    q: [-.0225046104, .0198053606, .6972796698, .7161720131],
  };
  const installed = trigger.position.z;
  for (const along of [.229, installed]) {
    trigger.position.z = along;
    trigger.updateWorldMatrix(true, true);
    const solids: {shape: SolidShape}[] = [];
    trigger.traverse(child => {
      if (child instanceof Mesh) for (const shape of meshSolids(child)) solids.push({shape});
    });
    const world = new SpatialContactWorld({skin_m: .0015});
    world.addFixture("paddle", solids);
    world.registerAgent(vesselAgentDef("produce", [0, 0, 0], visibleSolids(tray)));
    world.setAgentPose("produce", from, {body: from});
    const sweep = {from, to};
    const result = world.resolve([{id: "produce", root: sweep, links: {body: sweep}}]).agents.get("produce")!;
    if (along === installed) {
      expect(result.fraction).toBe(1);
      expect(result.contacts).toHaveLength(0);
    } else {
      expect(result.fraction).toBeLessThan(.01);
      expect(result.contacts.some(hit => hit.a.shape === 5 && hit.b.shape === 1)).toBe(true);
    }
  }
});

test("each rinse stream stops at the first drawn solid when the yoke crosses the spray", async () => {
  const p = await props(), tray = p.cargo.get("produce")!;
  const rawTray = tray.getObjectByName("carrot-on-board")!.parent!;
  const hardware = tray.children.filter((part): part is Mesh => part instanceof Mesh);
  const full = await loadScene("assets/commissary_catering_3200.glb");
  const sink = full.getObjectByName("fx_" + stations.sink.fixture.replaceAll("-", "_"))!;
  // The unheld pan frame measured at the end of a storage-start robot delivery.
  const seated = new Matrix4().fromArray([
    .0001004938323, -.0011212906045, -.9999993663040, 0,
    .0000467116110, .9999993702678, -.0011212859147, 0,
    .9999999938595, -.0000465988990, .0001005461463, 0,
    2.0984557130984, .9254084744079, -18.9064393065844, 1,
  ]);
  seated.decompose(tray.position, tray.quaternion, tray.scale);
  tray.updateWorldMatrix(true, true);
  const head = p.rinse.head, fitted = head.position.clone();
  for (const rose of [new Vector3(-.005, .318, 0), fitted]) {
    head.position.copy(rose);
    head.updateWorldMatrix(true, false);
    p.rinse.fitSink(sink);
    p.rinse.update(true, rawTray, 1, hardware);
    let caught = 0, obscured = 0, struckFood = 0, rimHits = 0;
    for (const jet of p.rinse.spray.children.slice(0, 7)) {
      const start = jet.localToWorld(new Vector3(0, -.5, 0));
      const end = jet.localToWorld(new Vector3(0, .5, 0));
      const ray = new Raycaster(start, end.clone().sub(start).normalize(), 0, 1);
      ray.layers.enableAll();
      const hits = ray.intersectObjects([rawTray, ...hardware, sink], true);
      const first = hits[0]!;
      expect(end.distanceTo(first.point)).toBeLessThan(1e-6);
      if (rawTray.getObjectById(first.object.id)) {
        if ((first.object as Mesh).geometry.type === "BoxGeometry" && first.object.name !== "prep-board-insert") {
          rimHits++;
          continue;
        }
        caught++;
        if (first.object.name !== "prep-board-insert") struckFood++;
      } else if (hardware.includes(first.object as Mesh) && hits.some(hit => rawTray.getObjectById(hit.object.id))) {
        obscured++;
      }
    }
    expect(p.rinse.exposure(rawTray, hardware)).toBe(caught / 7);
    if (rose === fitted) {
      expect(caught).toBe(7);
      expect(struckFood).toBeGreaterThan(2);
    } else {
      expect(obscured).toBeGreaterThan(0);
      expect(rimHits).toBe(1);
      expect(caught).toBeLessThan(7);
    }
  }
  // Accepted 32 Hz delivery. Two streams clear the tray, one strikes
  // the steel rim, and the other four land on food or the insert.
  tray.position.set(2.123764556824314, .92756575395018, -18.949588058178463);
  tray.quaternion.set(.0002095180146305941, .7070300516231796, .00022990128348576716, .707183434017883);
  tray.updateWorldMatrix(true, true);
  const exposure = p.rinse.exposure(rawTray, hardware);
  const jet = p.rinse.spray.children[3]!;
  const start = jet.localToWorld(new Vector3(0, -.5, 0));
  const end = jet.localToWorld(new Vector3(0, .5, 0));
  const ray = new Raycaster(start, end.clone().sub(start).normalize(), 0, 1);
  ray.layers.enableAll();
  const rim = ray.intersectObjects([rawTray, ...hardware, sink], true)[0]!;
  expect(rim.object.parent).toBe(rawTray);
  expect(rim.object.position.x).toBeCloseTo(-.084, 6);
  expect(end.distanceTo(rim.point)).toBeLessThan(1e-6);
  expect(exposure).toBe(4 / 7);
});

test("broccoli approach and scoop keep the planned rim-clearance pitch and clear the side-pan skin after a bowl pour", async () => {
  const { b, a } = atJob("broccoli-serve"), p = await props();
  const ladleTool = await MealUtensil.load("ladle", async id => (await new GLTFLoader().parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", dir)).arrayBuffer(), "")).scene);
  const actor = new KitchenStaffCrew(rig);
  const dt = 1 / 30;
  const passBox = raw.fixtures.find((f: { fixture_id: string }) => f.fixture_id === stations.pass.fixture).world_aabb_m;
  const sidePan = p.cargo.get("side-pan")!;
  const ladle = p.physical(b).find(prop => prop.id === "service-ladle")!.mesh;
  const world = new SpatialContactWorld({ skin_m: 0.0015 });
  world.registerAgent(vesselAgentDef("service-ladle", [0, 0, 0], visibleSolids(ladle)));
  let last = "", seq = 0, panVariant = -1;
  let overPan1: Vector3 | undefined, scoop1: Vector3 | undefined;
  let overPanInclination = Infinity, unfixedHorizontalDriftM = 0;
  let scoop1ClearedSkin = false, scoopTicks = 0, blockedTicks = 0;
  for (let i = 0; i < 1600; i++) {
    p.update(b);
    const variant = Number(sidePan.userData.portions);
    if (variant !== panVariant) {
      sidePan.updateWorldMatrix(true, true);
      world.registerAgent(vesselAgentDef("side-pan", [0, 0, 0], visibleSolids(sidePan)));
      world.detachVessel("side-pan", kitchenLocalPoseFromThreeMatrix(sidePan.matrixWorld));
      panVariant = variant;
    }
    const plan = p.tools.plan(b, a)!;
    if (last !== plan.key) {
      if (plan.key === "service-ladle/over-pan/broccoli/1") {
        overPan1 = plan.target.clone();
        const frame = actor.frames()[0]!;
        const p3 = frame.sockets.pinch_grip_R, g3 = frame.sockets.grip_R;
        overPanInclination = Math.atan2(p3[2] - g3[2], Math.hypot(p3[0] - g3[0], p3[1] - g3[1]));
        // Measure the horizontal error that hand-inclination-coupled heldPose would have injected here.
        const panRim = sidePan.localToWorld(new Vector3(0, 0.10, 0)).y;
        const scoopWork = broccoliScoopPoint(sidePan);
        const pitch = ladleTool.scoopPitchForRise(panRim + 0.094 - scoopWork.y);
        const stalePose = ladleTool.heldPose(frame, "scoop", undefined, pitch, 0);
        const low = ladleTool.lowestPointFromRim(stalePose, new Vector3());
        const staleTarget = ladleTool.pinchForWorkPoint(
          scoopWork.clone().sub(low).add(new Vector3(0, 0.0018, 0)),
          stalePose,
          new Vector3(),
          "pour_target",
        );
        unfixedHorizontalDriftM = Math.hypot(staleTarget.x - overPan1.x, staleTarget.z - overPan1.z);
      }
      if (plan.key === "service-ladle/scoop/broccoli/1") scoop1 = plan.target.clone();
      const d = stations[a.station], n = [Math.cos(d.yaw), Math.sin(d.yaw)];
      // Stand outside the pass counter edge, just as MealWorkcell docks on the walk map,
      // so reaching the back-row broccoli bowls produces the genuine low bowl-pour hand pitch.
      const face = (n[0]! >= 0 ? passBox.min_m[0] : passBox.max_m[0]) * n[0]! +
        (n[1]! >= 0 ? passBox.min_m[1] : passBox.max_m[1]) * n[1]!;
      const reach = Math.max(0.36, plan.stancePoint.x * n[0]! + -plan.stancePoint.z * n[1]! - face + 0.25);
      const goal = { x: plan.stancePoint.x - reach * n[0]!, y: -plan.stancePoint.z - reach * n[1]!, yaw: d.yaw };
      actor.dispatch({
        staff_id: a.worker, seq: ++seq, preset: "p50", ...(last ? {} : { at: goal }), goal,
        activity: "prep", gesture: plan.gesture,
        work_point: { x: plan.target.x, y: -plan.target.z, z: plan.target.y },
      });
      last = plan.key;
    }
    const motions = actor.propose(dt);
    const prop = p.physical(b, motions).find(s => s.id === "service-ladle")!;
    if (prop.motion) {
      const checkingPan = plan.key.includes("/scoop/broccoli/") || plan.key.includes("/lift-scoop/broccoli/");
      if (checkingPan) {
        scoopTicks++;
        world.setAgentPose("service-ladle", prop.motion.from, { body: prop.motion.from });
        const resolved = world.resolve([{
          id: "service-ladle", root: prop.motion, links: { body: prop.motion },
        }]).agents.get("service-ladle")!;
        if (resolved.fraction < 1 || resolved.contacts.length > 0) blockedTicks++;
      }
      p.accept("service-ladle", prop.motion.to);
    }
    actor.commitFraction(a.worker, 1);
    const f = actor.frames()[0]!;
    p.tools.observe(b, a, f);
    if (plan.key === "service-ladle/scoop/broccoli/1" && p.tools.plan(b, a)?.key === "service-ladle/lift-scoop/broccoli/1") {
      const surfaceY = broccoliScoopPoint(sidePan).y;
      const bottomY = new Box3().setFromObject(ladle, true).min.y;
      expect(bottomY).toBeGreaterThan(surfaceY + 0.0015);
      expect(bottomY).toBeLessThanOrEqual(surfaceY + 0.002);
      scoop1ClearedSkin = true;
      break;
    }
  }
  expect(overPan1).toBeDefined();
  expect(scoop1).toBeDefined();
  // Confirm portion 1 planned over-pan while the wrist still carried its low bowl-pour inclination,
  // where hand-coupled heldPose would have shifted the horizontal target by >40 mm.
  expect(overPanInclination).toBeLessThan(0.75);
  expect(unfixedHorizontalDriftM).toBeGreaterThan(0.04);
  // Over-pan and scoop must share the same horizontal work target so the cook docks clear of the handle.
  if (overPan1 && scoop1) expect(Math.hypot(overPan1.x - scoop1.x, overPan1.z - scoop1.z)).toBeLessThan(1e-6);
  expect(scoopTicks).toBeGreaterThan(10);
  expect(blockedTicks).toBe(0);
  expect(scoop1ClearedSkin).toBe(true);
});

test("MealToolsWork.observe() ignores non-finite frame timestamps and zeroes pan stockKg after 25 soup portions", async () => {
  const p = await props();
  const b = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
  const a: MealAssignment = { id: "serve", worker: "chef-line", station: "pass", phase: "collect", progress: 0 };
  p.update(b);
  const firstPlan = p.tools.plan(b, a)!;
  expect(firstPlan.toolId).toBe("service-ladle");

  const actor = new KitchenStaffCrew(rig);
  const goal = { x: 5.5, y: 13.4, yaw: Math.PI / 2 };
  actor.dispatch({
    staff_id: a.worker, seq: 1, preset: "p50", at: goal, goal, activity: "prep", gesture: "touch",
    work_point: { x: firstPlan.target.x, y: -firstPlan.target.z, z: firstPlan.target.y },
  });
  for (let i = 0; i < 60; i++) actor.step(1 / 30);
  const frame = actor.frames()[0]!;
  expect(frame.phase).toBe("working");

  // Injecting a non-finite timestamp must not overwrite h.frame or poison priorTime.
  expect(p.tools.observe(b, a, { ...frame, time_s: Number.POSITIVE_INFINITY })).toBe(false);
  expect(p.tools.observe(b, a, { ...frame, time_s: Number.NaN })).toBe(false);
  expect(p.tools["slots"]["service-ladle"].hold?.frame).toBeUndefined();

  // Subsequent finite frame still advances normally (pickup -> lift when hand is at accepted ladle pose).
  expect(p.tools.observe(b, a, frame)).toBe(false);
  expect(p.tools["slots"]["service-ladle"].hold?.frame?.time_s).toBe(frame.time_s);

  // During h.step === "pan" after 25 soup portions are served, observe() passes stockKg = 0 to ServingLadle
  // so any residual soup left in a tilted pan cannot discharge unaccepted mass.
  const b2 = new KitchenMealService(stations, lab, "human", "minestrone", "pass");
  b2.assignments.set(a.worker, a);
  for (let i = 0; i < 25; i++) expect(b2.servePortion("pasta", i)).toBe(true);
  for (let i = 0; i < 25; i++) expect(b2.servePortion("soup", i)).toBe(true);
  // Add a small residual amount in soup hotel and tilt the soup pan.
  b2.soup.add(0.05, 0.15, 75);
  p.update(b2);
  const { source, bowls, obstructions, support } = p.tools["geometry"].soupServing(24);
  source.quaternion.copy(new Quaternion().setFromAxisAngle(new Vector3(1, 0, -1).normalize(), 1.3));
  source.updateMatrixWorld(true);
  p.tools.reset();
  const slot = p.tools["slots"]["service-ladle"];
  slot.hold = { worker: a.worker, job: "serve", step: "pan", component: "soup", ordinal: 24, contactAt: -Infinity };
  const { ServingPanAction } = await import("./kitchen/serving_pan");
  const { bowlAperture } = await import("./kitchen/serving_ladle");
  p.tools.pan = new ServingPanAction(source, bowls.map(bowlAperture), a.worker, stations.pass, support, obstructions);
  p.tools.observe(b2, a, { ...frame, time_s: 1.0 });
  p.tools.observe(b2, a, { ...frame, time_s: 1.05 });
  expect(p.tools.soup.reading(24).tippedKg).toBe(0);
  expect(p.tools.soup.reading(24).withdrawnKg).toBe(0);
});
