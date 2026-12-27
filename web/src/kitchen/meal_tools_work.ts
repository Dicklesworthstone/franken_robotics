import { InstancedMesh, Line3, Quaternion, Vector3 } from "three";
import type { KitchenMealService, MealAssignment } from "./meal_service";
import type { StaffFrame, StaffGesture, StaffMotionProposal } from "./kitchen_staff";
import { MealUtensil, type UtensilUse } from "./meal_utensils";
import type { LinkMotion, RigidPose } from "./spatial_contacts";
import { bowlAperture, orientedPose, ServingLadle, servingOrientation, type ServingVessels } from "./serving_ladle";
import { ServingPanAction } from "./serving_pan";
import { pastaPourRoll, ServingPasta } from "./serving_pasta";

type Part="soup"|"pasta"|"broccoli";
type Step="pickup"|"lift"|"over-board"|"work"|"lift-cut"|"over-pan"|"scoop"|"lift-scoop"|"over-bowl"|"pour"|"lift-pour"|"return"|"reseat"|"clear"|"pan"|"done";
export type WorkToolId="prep-knife"|"service-ladle";
export interface ToolPlan {
  key:string; target:Vector3; leftTarget?:Vector3; stancePoint:Vector3;
  held:boolean; gesture:StaffGesture; preserveGripDuringWalk?:boolean;
  rightElbowSwivelRad?:number;
  toolId:WorkToolId|"soup-pan";
}
export interface ToolFixture {tool:MealUtensil; park:RigidPose}
export interface ToolWorkGeometry {
  boardY():number;
  panInterior(component:Part):{floor:number;rim:number;surface?:number};
  soupServing(ordinal:number):ServingVessels & {support?:import("three").Object3D};
  pastaServing():ServingVessels;
  cookedElbows:InstancedMesh;
  /** The actual carrot position, liquid/cooked food in its pan, or the opening of the receiving family bowl. */
  foodPoint(job:MealAssignment["id"],component:Part,ordinal:number,receiving:boolean,releasedFraction?:number):Vector3;
  stancePoint(job:MealAssignment["id"],component:Part,ordinal:number,phase:"rack"|"scoop"|"pour"):Vector3;
}
type Hold = {worker:string;job:MealAssignment["id"];step:Step;component:Part;ordinal:number;frame?:StaffFrame;contactAt:number;
  finishedAt?:ToolPlan;
  pastaPour?:{loadedKg:number;releasedFraction:number};
  finishSoup?:boolean;scoopPitch?:number;scoopRoll?:number;sourceRim?:Vector3;lastCut?:{at:number;mid:Vector3};command?:{phase:string;target:Vector3;stancePoint:Vector3;gesture:StaffGesture;revision:number;at:number}};
type Slot = ToolFixture & {id:WorkToolId;accepted:RigidPose;hold?:Hold};
const toThree=(p:RigidPose)=>new Vector3(p.p[0],p.p[2],-p.p[1]);
const kq=(p:RigidPose)=>new Quaternion(...p.q);
const pinch=(f:StaffFrame)=>new Vector3(f.sockets.pinch_grip_R[0],f.sockets.pinch_grip_R[2],-f.sockets.pinch_grip_R[1]);
const utensilOf=(job:MealAssignment["id"]):WorkToolId|null=>job==="knife"?"prep-knife":job==="serve"||job==="broccoli-serve"?"service-ladle":null;
const isHeld=(s:Step)=>s!=="pickup"&&s!=="clear"&&s!=="pan"&&s!=="done";
const atDish=(s:Step)=>s==="over-bowl"||s==="pour"||s==="lift-pour";
const useOf=(s:Slot):UtensilUse=>s.id==="prep-knife"?"chop":s.hold&&atDish(s.hold.step)?"pour":"scoop";
// Draw the blade diagonally across the exposed carrot, past the free end of the steel yoke.
const cuttingYaw=-1.05;

/** Custody advances only from the accepted cook and the accepted transform returned by the contact solver. */
export class MealToolsWork {
  private readonly slots:Record<WorkToolId,Slot>;
  readonly soup:ServingLadle;
  readonly pasta:ServingPasta;
  pan?:ServingPanAction;
  constructor(fixtures:Record<WorkToolId,ToolFixture>,private readonly geometry:ToolWorkGeometry) {
    const slot=(id:WorkToolId):Slot=>({id,...fixtures[id],accepted:fixtures[id].park});
    this.slots={"prep-knife":slot("prep-knife"),"service-ladle":slot("service-ladle")};
    this.soup=new ServingLadle(fixtures["service-ladle"].tool,geometry.soupServing);
    this.pasta=new ServingPasta(fixtures["service-ladle"].tool,geometry.pastaServing,geometry.cookedElbows);
    this.reset();
  }
  reset() {
    this.soup.reset();
    this.pasta.reset();
    this.pan=undefined;
    for(const s of Object.values(this.slots)){s.hold=undefined;s.accepted=s.park;s.tool.applyPose(s.park);}
  }
  portion(){
    const h=this.slots["service-ladle"].hold;
    return h&&(h.step==="lift-scoop"||h.step==="over-bowl"||h.step==="pour")?{component:h.component,ordinal:h.ordinal}:null;
  }
  get bladeInRow(){
    const step=this.slots["prep-knife"].hold?.step;
    return step==="work"||step==="lift-cut";
  }
  get cutting(){return this.slots["prep-knife"].hold?.step==="work";}
  private state(b:KitchenMealService,a:MealAssignment) {
    const id=utensilOf(a.id);if(!id)return null;
    const s=this.slots[id];
    if(s.hold?.job!==a.id||s.hold.worker!==a.worker){
      // A second worker cannot acquire an implement still in someone else's custody.
      if(s.hold&&s.hold.step!=="done")return null;
      // The USDA recipe places the macaroni in the bowls before the minestrone is ladled over it.
      const component:Part=a.id==="broccoli-serve"?"broccoli":b.portionsServed("pasta")<25?"pasta":"soup";
      s.hold={worker:a.worker,job:a.id,step:"pickup",component,ordinal:b.portionsServed(component),contactAt:-Infinity};
    }
    return s as Slot&{hold:Hold};
  }
  plan(b:KitchenMealService,a:MealAssignment):ToolPlan|null {
    const s=this.state(b,a);if(!s)return null;
    const plan=this.toolPlan(b,a,s);
    // The short cook reaches across both pans, first with the ladle
    // and then with both hands on the soup pan. Lift the right elbow
    // over the adjacent steel without moving either grip target.
    if(a.id==="serve"&&s.hold.frame?.preset==="p05"&&plan.held)
      return {...plan,rightElbowSwivelRad:Math.PI/3};
    return plan;
  }
  private toolPlan(b:KitchenMealService,a:MealAssignment,s:Slot&{hold:Hold}):ToolPlan {
    const h=s.hold;
    if(h.step==="done"&&h.finishedAt)return h.finishedAt;
    if(h.step==="pan"&&this.pan)return this.pan.plan(b.portionsServed("soup"));
    const key=[s.id,h.step,h.component,h.ordinal].join("/");
    const preserveGripDuringWalk=s.id==="service-ladle"&&h.component==="soup"&&isHeld(h.step);
    if(h.command?.phase===key){
      const c=h.command;
      return {key:c.revision?key+"@"+c.revision:key,target:c.target.clone(),stancePoint:c.stancePoint.clone(),held:isHeld(h.step),gesture:c.gesture,toolId:s.id,preserveGripDuringWalk};
    }
    const target=toThree(s.park);
    let gesture:StaffGesture="touch";
    const travelY=target.y+0.17;
    if(h.step==="lift"||h.step==="return"||h.step==="clear"||h.step==="done")target.y+=s.id==="service-ladle"?0.17:0.10;
    if(h.step==="clear"&&s.id==="service-ladle"&&h.frame){
      // Withdraw the whole hand onto the aisle side of the parked steel before
      // turning toward the next implement. The pinch clears ahead of the palm.
      target.addScaledVector(new Vector3(Math.cos(h.frame.root.yaw),0,-Math.sin(h.frame.root.yaw)),-0.18);
    }
    if(h.step==="lift-scoop"||h.step==="lift-pour"){
      target.copy(toThree(s.accepted));target.y=travelY;
    }
    if(h.step==="lift-cut"){
      // Withdraw the edge toward the open aisle as it rises. Straight up
      // catches the underside of the steel yoke after a successful rock cut.
      target.copy(toThree(s.accepted));target.y+=0.075;
      target.addScaledVector(new Vector3(Math.cos(h.frame!.root.yaw),0,-Math.sin(h.frame!.root.yaw)),-0.12);
    }
    if(h.step==="over-board"){
      const above=this.geometry.foodPoint(a.id,h.component,h.ordinal,false);
      // Lower the knife on the aisle side before tipping the edge into the row.
      // Rolling over the centre of the bin sweeps the blade through its fixed handle.
      above.y+=0.095;
      above.addScaledVector(new Vector3(Math.cos(h.frame!.root.yaw),0,-Math.sin(h.frame!.root.yaw)),-0.090);
      s.tool.pinchForWorkPoint(above,s.tool.heldPose(h.frame!,"chop",undefined,undefined,cuttingYaw),target,"blade_belly");
    }
    if(h.step==="work"||h.step==="scoop"||h.step==="pour"||h.step==="over-pan"||h.step==="over-bowl"){
      const work=this.geometry.foodPoint(a.id,h.component,h.ordinal,atDish(h.step));
      const frame=h.frame!;
      // Choose the blade's working angle for a palm above the board and contact on its forward belly.
      // The live held pose still solves the real tip against the actual board, using the accepted hand height.
      const board=h.step==="work"?pinch(frame).y-Math.max(0.138,work.y-this.geometry.boardY()+0.119):undefined;
      const pan=h.step==="scoop"||h.step==="over-pan"?this.geometry.panInterior(h.component):null;
      if(pan){
        // The actual P50 hand extends about 77 mm below the pinch at this reach. Raise the handle
        // on shallow food to keep that hand clear while the bowl still enters the contents.
        h.scoopPitch=s.tool.scoopPitchForRise(pan.rim+0.094-work.y);
      }
      let pose=s.tool.heldPose(frame,useOf(s),board,h.scoopPitch,h.step==="work"?cuttingYaw:0);
      if(s.id==="service-ladle"&&h.component==="broccoli"&&(h.step==="over-pan"||h.step==="scoop")) {
        // Hold the broccoli scoop at its planned rim-clearance pitch through approach and dip
        // so the cook docks clear of the handle before lowering and the cup never pitches into the pan.
        pose=orientedPose(pose,servingOrientation(frame.root.yaw,h.scoopPitch??0.37,0));
      }
      if(s.id==="service-ladle"&&h.component==="pasta"&&h.step==="pour") {
        // Cooked elbows clear the folded steel lip when the wrist rolls past vertical.
        pose=orientedPose(pose,servingOrientation(frame.root.yaw,0,pastaPourRoll));
      }
      if (s.id==="service-ladle" && h.component==="soup") {
        let pitch=pan?h.scoopPitch??0.37:0;
        if (pan) {
          const assigned = (1 + h.ordinal % 5) * b.servingTargetKg("soup",h.ordinal);
          const stillNeeded = assigned - b.familySoup[Math.floor(h.ordinal / 5)]!.contentsKg;
          // The immersed edge can sit well below the visible surface. Size the wrist
          // clearance from the actual low steel, including the roll that meters the cup.
          for(let i=0;i<4;i++){
            h.scoopRoll=this.soup.scoopRoll(frame.root.yaw,pitch,work,pan.surface??pan.floor,Math.max(0,stillNeeded));
            const rotation=servingOrientation(frame.root.yaw,pitch,h.scoopRoll);
            const rim=this.soup.scoopRim(work,rotation);
            const grip=s.tool.pinchForWorkPoint(rim,orientedPose(pose,rotation),new Vector3(),"pour_target");
            const shortfall=pan.rim+0.115-grip.y;
            if(shortfall<=0.0001||pitch>=0.70||i===3)break;
            pitch=Math.min(0.70,pitch+shortfall/0.22);
          }
          h.scoopPitch=pitch;
        }
        pose=orientedPose(pose,servingOrientation(frame.root.yaw,pitch,pan?h.scoopRoll:h.step==="pour"?2.0:0));
      }
      if(pan){
        // The last pasta portions form a shallow layer. Graze its bottom with enough clearance
        // for the contact solver's 1.5 mm skin and the real metal depth at the chosen angle.
        const low=s.tool.lowestPointFromRim(pose,new Vector3());
        if(h.component==="broccoli")work.sub(low).y+=0.0018;
        else if(h.component==="soup")work.copy(this.soup.scoopRim(work,servingOrientation(frame.root.yaw,h.scoopPitch!,h.scoopRoll)));
        else work.y=Math.max(work.y,pan.floor-low.y+0.002);
        h.sourceRim=work.clone();
      }
      s.tool.pinchForWorkPoint(work,pose,target,h.step==="work"?"blade_belly":"pour_target");
      if(h.step==="over-pan"||h.step==="over-bowl")target.y=travelY;
      if(h.step==="work"){
        // The upstream rock-chop commands grip_R, displaced 70 mm to the cook's right and 20…50 mm up.
        // Place that commanded point so the actual pinch and the forward belly of the catalog blade meet the produce.
        const palm=frame.sockets.grip_R, tip=pinch(frame);
        target.sub(tip.sub(new Vector3(palm[0],palm[2],-palm[1])));
        target.addScaledVector(new Vector3(Math.sin(frame.root.yaw),0,Math.cos(frame.root.yaw)),-0.07);
        target.y-=0.035;gesture="chop";
      }
    }
    const phase=h.step==="scoop"||h.step==="over-pan"||h.step==="lift-scoop"?"scoop":atDish(h.step)?"pour":"rack";
    const stancePoint=this.geometry.stancePoint(a.id,h.component,h.ordinal,phase);
    h.command={phase:key,target:target.clone(),stancePoint,gesture,revision:0,at:h.frame?.time_s??0};
    return {key,target,stancePoint:stancePoint.clone(),held:isHeld(h.step),gesture,toolId:s.id,preserveGripDuringWalk};
  }

  observe(b:KitchenMealService,a:MealAssignment,f:StaffFrame,bladeTouch?:boolean,
    supports?: (tool:string, holder:string, fixture:string)=>boolean):boolean|null {
    const s=this.state(b,a);if(!s)return null;
    const h=s.hold,hand=pinch(f),park=toThree(s.park);
    if(f.staff_id!==h.worker)return false;
    if(!Number.isFinite(f.time_s))return h.step==="done";
    const p=toThree(s.accepted),near=(v:Vector3,r:number)=>hand.distanceTo(v)<=r;
    const priorTime=h.frame?.time_s;h.frame=f;
    if(h.step==="done")return true;
    const servingSoup=s.id==="service-ladle"&&h.component==="soup";
    const servingPasta=s.id==="service-ladle"&&h.component==="pasta";
    if(servingPasta&&this.pasta.active) {
      this.pasta.observe(f.time_s);
      b.receiveServingPasta(a.worker,this.pasta.reading(h.ordinal));
    }
    if(servingSoup && (isHeld(h.step)||h.step==="pan")) {
      const pan=this.geometry.panInterior("soup");
      const ordinal=h.step==="pan"?Math.min(24,b.portionsServed("soup")):h.ordinal;
      const reading=this.soup.observe(f.time_s,ordinal,{
        held:near(p,0.022),dip:h.step==="scoop"&&b.soup.temperatureC>=60,withdraw:h.step==="lift-scoop"&&b.soup.temperatureC>=60,
        floor:pan.floor,level:pan.surface??pan.floor,stockKg:b.portionsServed("soup")<25?b.soup.contentsKg:0,
      },b.dishes.map((d,i)=>(d?.pastaKg??0)+Math.max(0,(d?.soupKg??0)-this.soup.settledKgByBowl[i]!)));
      b.receiveServingLadle(a.worker,reading);
    }
    if(h.step==="pan"&&this.pan){
      const ordinal=b.portionsServed("soup"), pass=b.soupAtPass;
      const family=Math.min(b.familySoup.length-1,Math.floor(ordinal/5));
      const withdrawal=this.pan.step==="withdraw"?this.pan.plan(ordinal):undefined;
      this.pan.update(f,ordinal,pass.airborneKg,b.soup.contentsKg,Math.max(0,5*pass.kgPerGuest-b.familySoup[family]!.contentsKg),
        () => Boolean(supports?.("soup-pan",h.worker,b.stations.pass.fixture)));
      b.soupHeldAtPass=this.pan.held;
      if(this.pan.done){
        this.pan=undefined;h.finishSoup=false;h.component="pasta";h.ordinal=b.portionsServed("pasta");
        h.step=h.ordinal<25?"pickup":"done";
        // Both hands have cleared the supported hotel. Finish here, even when
        // the scheduler still owes a fraction of a second of serving time.
        if(h.step==="done"&&withdrawal)h.finishedAt={...withdrawal,key:"soup-pan/done/soup/"+ordinal};
      }
      return h.step==="done";
    }
    if(f.phase!=="working"||priorTime!==undefined&&f.time_s<=priorTime+1e-7)return false;
    if(h.step==="pickup"){
      if(near(p,0.018))h.step="lift";
      return false;
    }
    if(h.step==="clear"){
      const clearOfTool=s.id==="service-ladle"?Boolean(h.command&&near(h.command.target,0.019)):
        hand.y-park.y>=0.067&&hand.distanceTo(park)>=0.075;
      if(clearOfTool){
        if(h.finishSoup){
          const {source,bowls,obstructions,support}=this.geometry.soupServing(h.ordinal);
          this.pan=new ServingPanAction(source,bowls.map(bowlAperture),h.worker,b.stations.pass,support,obstructions);h.step="pan";
        }else h.step="done";
      }
      return h.step==="done";
    }
    // A blocked stroke leaves its old metal pose in the scene. Only a real hand gripping that pose can advance it.
    if(!near(p,0.022))return false;
    if(h.step==="lift"||h.step==="return"){
      // Turn the blade flat above its magnetic support before the hand starts lowering it onto the rails.
      const aligned=s.id!=="prep-knife"||h.step!=="return"||kq(s.accepted).angleTo(kq(s.park))<0.02;
      if(aligned&&p.y-park.y>=(s.id==="service-ladle"?0.142:0.072) && Math.hypot(p.x-park.x,p.z-park.z)<0.035)
        h.step=h.step==="return"?"reseat":s.id==="prep-knife"?"over-board":"over-pan";
      return false;
    }
    if(h.step==="reseat"){
      if(p.distanceTo(park)<=0.006&&kq(s.accepted).angleTo(kq(s.park))<0.04&&
        supports?.(s.id,h.worker,"vessel:"+s.id+"-rest"))h.step="clear";
      return false;
    }
    if(h.step==="over-board"){
      if(h.command&&near(h.command.target,0.025))h.step="work";
      return false;
    }
    if(h.step==="lift-cut"){
      const rowY=this.geometry.foodPoint(a.id,h.component,h.ordinal,false).y;
      const edgeY=Math.min(s.tool.socketWorld("blade_tip",new Vector3()).y,s.tool.socketWorld("blade_heel",new Vector3()).y);
      if(h.command&&near(h.command.target,0.025)&&edgeY>rowY+0.035)h.step="return";
      return false;
    }
    if(h.step==="over-pan"||h.step==="over-bowl"||h.step==="lift-scoop"||h.step==="lift-pour"){
      if(h.command&&near(h.command.target,0.028)){
        if(h.step==="over-pan"){
          const source=servingSoup?this.geometry.panInterior("soup"):undefined;
          // Once the heel is less than half the original cup depth, finish
          // at the rolled corner with both hands rather than scraping steel.
          if(source?.surface!==undefined&&source.surface-source.floor<0.024){
            h.finishSoup=true;h.step="return";
          }else h.step="scoop";
        }
        else if(h.step==="over-bowl")h.step="pour";
        else if(h.step==="lift-scoop")h.step="over-bowl";
        else{
          if(a.id==="serve"&&b.portionsServed(h.component)>h.ordinal){
            const other=h.component==="soup"?"pasta":"soup";
            if(b.portionsServed(h.component)>=25&&b.portionsServed(other)<25)h.component=other;
          }
          h.ordinal=b.portionsServed(h.component);h.step=h.ordinal>=25?"return":"over-pan";
        }
      }
      return Number.isFinite(h.contactAt)&&b.remainingWorkS(a)>0.30;
    }
    const pastaPour=servingPasta&&h.step==="pour"?h.pastaPour:undefined;
    const released=pastaPour?Math.max(0,Math.min(1,1-b.pastaInLadle.contentsKg/pastaPour.loadedKg)):0;
    const work=this.geometry.foodPoint(a.id,h.component,h.ordinal,h.step==="pour",released);
    if(pastaPour&&h.command&&released>pastaPour.releasedFraction){
      // Advance the wrist along the dish as food actually clears the cup.
      // A jammed outlet holds its place, and the hand and steel still undergo swept contact.
      const oldAim=this.geometry.foodPoint(a.id,h.component,h.ordinal,true,pastaPour.releasedFraction);
      h.command.target.add(work.clone().sub(oldAim));
      h.command.revision++;
      pastaPour.releasedFraction=released;
    }
    if(h.step==="work"){
      const edge=new Line3(s.tool.socketWorld("blade_heel",new Vector3()),s.tool.socketWorld("blade_tip",new Vector3()));
      const mid=edge.getCenter(new Vector3()),prior=h.lastCut;
      const moving=prior&&f.time_s>prior.at+1e-7&&mid.distanceTo(prior.mid)>0.00005;
      h.lastCut={at:f.time_s,mid};
      if(moving&&bladeTouch!==false&&f.gesture==="chop"&&edge.closestPointToPoint(work,true,new Vector3()).distanceTo(work)<0.019)h.contactAt=f.time_s;
      const cutting=Boolean(moving&&f.gesture==="chop"&&f.time_s-h.contactAt<0.50);
      if(cutting&&b.remainingWorkS(a)<=0.30){h.step="lift-cut";return false;}
      return cutting;
    }
    const rim=s.tool.socketWorld("pour_target",new Vector3());
    const bowlNormal=new Vector3(0,1,0).transformDirection(s.tool.mesh.matrixWorld);
    const onSource=h.step==="scoop";
    if(onSource&&h.sourceRim)work.copy(h.sourceRim);
    const pan=onSource?this.geometry.panInterior(h.component):null;
    const bottom=pan?rim.y-s.tool.depthBelowRim(s.accepted):0;
    const inFood=!pan||bottom>=pan.floor-0.001&&(pan.surface===undefined||bottom<=pan.surface+0.002);
    const touches=inFood&&rim.distanceTo(work)<(onSource?0.026:0.035) && (onSource?servingSoup||bowlNormal.y>0.76:bowlNormal.y<0.59);
    const command=h.command;
    if(!touches&&command&&f.time_s-command.at>0.45&&near(command.target,0.022)&&rim.distanceTo(work)>0.022){
      // Between stations the settled wrist pitch changes. Correct the actual rim error once the pinch is on its
      // prior command. Only the new target changes; metal and hand still traverse a real, accepted trajectory.
      const correction=work.clone().sub(rim).clampLength(0,0.075);
      command.target.add(correction);command.revision++;command.at=f.time_s;
    }
    if(touches){
      if(onSource){
        const atScoopAngle=!servingSoup||s.tool.mesh.getWorldQuaternion(new Quaternion()).angleTo(
          servingOrientation(f.root.yaw,h.scoopPitch??0.37,h.scoopRoll??0))<1e-6;
        const filled=servingPasta&&this.pasta.scoop(f.time_s,b.pastaScoopKg(h.ordinal),b.pasta.contentsKg);
        if(filled){
          const scoop=this.pasta.reading(h.ordinal);
          b.receiveServingPasta(a.worker,scoop);
          h.pastaPour={loadedKg:scoop.heldKg,releasedFraction:0};
        }
        if(atScoopAngle&&(!servingSoup||this.soup.fullAtThisPose)&&(!servingPasta||filled)){h.step="lift-scoop";h.contactAt=f.time_s;}
      }
      else if(servingSoup ? this.soup.heldKg<=1e-8&&b.soupAtPass.airborneKg<=1e-8 :
        servingPasta ? b.pastaAtPass && b.pastaAtPass.heldKg<=1e-8 && b.pastaAtPass.airborneKg<=1e-8 :
        b.servePortion(h.component,h.ordinal)){
        h.step="lift-pour";h.contactAt=f.time_s;
      }
    }
    return Number.isFinite(h.contactAt) && b.remainingWorkS(a)>0.30;
  }

  /** Registered as the worker's carried mesh; start is the previously accepted metal pose, never an unconstrained hand. */
  physical(proposals:readonly StaffMotionProposal[]) {
    const utensils=Object.values(this.slots).map(s=>{
      const h=s.hold, holder=h&&isHeld(h.step)?h.worker:null;
      const proposal=holder?proposals.find(p=>p.staff_id===holder):undefined;
      let motion:LinkMotion|undefined;
      if(proposal&&h){
        const walking=h.step==="over-pan"||h.step==="over-bowl";
        // Sweep the edge just above the polymer insert. The same 1.5 mm contact skin protects
        // the board throughout a fast wrist rotation while the edge still cuts into the carrot.
        const to=s.tool.heldMotion(proposal,walking?"carry":useOf(s),h.step==="work"?this.geometry.boardY()+0.0025:undefined,h.scoopPitch,
          h.step==="work"||h.step==="over-board"?cuttingYaw:0).to;
        // Lift straight out of the vessel at the accepted angle. Carry the bowl upright across adjacent dishes.
        const straight=h.step==="lift-cut"||h.step==="lift-scoop"||h.step==="lift-pour";
        const level=h.step==="lift"||h.step==="return"||h.step==="reseat";
        const soup=s.id==="service-ladle"&&h.component==="soup";
        const broccoliScoop=s.id==="service-ladle"&&h.component==="broccoli"&&h.step==="scoop";
        const dipping=h.step==="scoop"||h.step==="lift-scoop";
        const angle=soup?servingOrientation(proposal.to.yaw,dipping?h.scoopPitch??0.37:0,dipping?h.scoopRoll:h.step==="pour"||h.step==="lift-pour"?2.0:0):
          broccoliScoop?servingOrientation(proposal.to.yaw,h.scoopPitch??0.37,0):
          s.id==="service-ladle"&&h.component==="pasta"&&h.step==="pour"?servingOrientation(proposal.to.yaw,0,pastaPourRoll):undefined;
        const rot=level?kq(s.park):angle?kq(orientedPose(to,angle)):straight?kq(s.accepted):kq(to);
        // Match the P05 wrist's 3 rad/s slew while releasing macaroni.
        // The last piece inherits the moving rim's velocity on exit.
        const rollPasta=h.frame?.preset==="p05"&&h.component==="pasta"&&h.step==="pour";
        const turn=kq(s.accepted).rotateTowards(rot,(rollPasta?3:3.4)*proposal.dt_s);
        to.q=[turn.x,turn.y,turn.z,turn.w];motion={from:s.accepted,to};
      }
      return {id:s.id,mesh:s.tool.mesh,holder,motion};
    });
    return this.pan?[...utensils,this.pan.physical(proposals)]:utensils;
  }
  accept(id:string,pose:RigidPose) {
    if(id==="soup-pan"&&this.pan){this.pan.accept(pose);return true;}
    if(id!=="prep-knife"&&id!=="service-ladle")return false;
    const s=this.slots[id];s.accepted=pose;s.tool.applyPose(pose);return true;
  }
}
