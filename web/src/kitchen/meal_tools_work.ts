import { Line3, Quaternion, Vector3 } from "three";
import type { KitchenMealService, MealAssignment } from "./meal_service";
import type { StaffFrame, StaffGesture, StaffMotionProposal } from "./kitchen_staff";
import { MealUtensil, type UtensilUse } from "./meal_utensils";
import type { LinkMotion, RigidPose } from "./spatial_contacts";

type Part="soup"|"pasta"|"broccoli";
type Step="pickup"|"lift"|"work"|"scoop"|"pour"|"return"|"reseat"|"clear"|"done";
export type WorkToolId="prep-knife"|"service-ladle";
export interface ToolPlan { key:string; target:Vector3; gesture:StaffGesture; toolId:WorkToolId }
export interface ToolFixture {tool:MealUtensil; park:RigidPose}
export interface ToolWorkGeometry {
  boardY():number;
  /** The actual carrot position, liquid/cooked food in its pan, or the opening of the receiving family bowl. */
  foodPoint(job:MealAssignment["id"],component:Part,ordinal:number,receiving:boolean):Vector3;
}
type Hold = {worker:string;job:MealAssignment["id"];step:Step;component:Part;ordinal:number;frame?:StaffFrame;contactAt:number;
  command?:{phase:string;target:Vector3;gesture:StaffGesture;revision:number;at:number}};
type Slot = ToolFixture & {id:WorkToolId;accepted:RigidPose;hold?:Hold};
const toThree=(p:RigidPose)=>new Vector3(p.p[0],p.p[2],-p.p[1]);
const kq=(p:RigidPose)=>new Quaternion(...p.q);
const pinch=(f:StaffFrame)=>new Vector3(f.sockets.pinch_grip_R[0],f.sockets.pinch_grip_R[2],-f.sockets.pinch_grip_R[1]);
const utensilOf=(job:MealAssignment["id"]):WorkToolId|null=>job==="knife"?"prep-knife":job==="serve"||job==="broccoli-serve"?"service-ladle":null;
const isHeld=(s:Step)=>s!=="pickup"&&s!=="clear"&&s!=="done";
const useOf=(s:Slot):UtensilUse=>s.id==="prep-knife"?"chop":s.hold?.step==="pour"?"pour":"scoop";

/** Custody advances only from the accepted cook and the accepted transform returned by the contact solver. */
export class MealToolsWork {
  private readonly slots:Record<WorkToolId,Slot>;
  constructor(fixtures:Record<WorkToolId,ToolFixture>,private readonly geometry:ToolWorkGeometry) {
    const slot=(id:WorkToolId):Slot=>({id,...fixtures[id],accepted:fixtures[id].park});
    this.slots={"prep-knife":slot("prep-knife"),"service-ladle":slot("service-ladle")};this.reset();
  }
  reset() {
    for(const s of Object.values(this.slots)){s.hold=undefined;s.accepted=s.park;s.tool.applyPose(s.park);}
  }
  private state(b:KitchenMealService,a:MealAssignment) {
    const id=utensilOf(a.id);if(!id)return null;
    const s=this.slots[id];
    if(s.hold?.job!==a.id||s.hold.worker!==a.worker){
      // A second worker cannot acquire an implement still in someone else's custody.
      if(s.hold&&s.hold.step!=="done")return null;
      const component:Part=a.id==="broccoli-serve"?"broccoli":b.portionsServed("soup")<=b.portionsServed("pasta")?"soup":"pasta";
      s.hold={worker:a.worker,job:a.id,step:"pickup",component,ordinal:b.portionsServed(component),contactAt:-Infinity};
    }
    return s as Slot&{hold:Hold};
  }
  plan(b:KitchenMealService,a:MealAssignment):ToolPlan|null {
    const s=this.state(b,a);if(!s)return null;
    const h=s.hold, key=[s.id,h.step,h.component,h.ordinal].join("/");
    if(h.command?.phase===key){
      const c=h.command;
      return {key:c.revision?key+"@"+c.revision:key,target:c.target.clone(),gesture:c.gesture,toolId:s.id};
    }
    const target=toThree(s.park);
    let gesture:StaffGesture="touch";
    if(h.step==="lift"||h.step==="return"||h.step==="clear"||h.step==="done")target.y+=0.10;
    if(h.step==="work"||h.step==="scoop"||h.step==="pour"){
      const work=this.geometry.foodPoint(a.id,h.component,h.ordinal,h.step==="pour");
      const frame=h.frame!;
      const pose=s.tool.heldPose(frame,useOf(s),h.step==="work"?this.geometry.boardY():undefined);
      s.tool.pinchForWorkPoint(work,pose,target);
      if(h.step==="work"){
        // The upstream rock-chop commands grip_R, displaced 70 mm to the cook's right and 20…50 mm up.
        // Place that commanded point so the actual pinch and the middle of the catalog blade meet the produce.
        const palm=frame.sockets.grip_R, tip=pinch(frame);
        target.sub(tip.sub(new Vector3(palm[0],palm[2],-palm[1])));
        target.addScaledVector(new Vector3(Math.sin(frame.root.yaw),0,Math.cos(frame.root.yaw)),-0.07);
        target.y-=0.035;gesture="chop";
      }
    }
    h.command={phase:key,target:target.clone(),gesture,revision:0,at:h.frame?.time_s??0};
    return {key,target,gesture,toolId:s.id};
  }

  observe(b:KitchenMealService,a:MealAssignment,f:StaffFrame):boolean|null {
    const s=this.state(b,a);if(!s)return null;
    const h=s.hold,hand=pinch(f),park=toThree(s.park);
    if(f.staff_id!==h.worker)return false;
    const p=toThree(s.accepted),near=(v:Vector3,r:number)=>hand.distanceTo(v)<=r;
    h.frame=f;
    if(h.step==="done")return true;
    if(f.phase!=="working")return false;
    if(h.step==="pickup"){
      if(near(p,0.018))h.step="lift";
      return false;
    }
    if(h.step==="clear"){
      if(hand.y-park.y>=0.067&&hand.distanceTo(park)>=0.075)h.step="done";
      return h.step==="done";
    }
    // A blocked stroke leaves its old metal pose in the scene. Only a real hand gripping that pose can advance it.
    if(!near(p,0.022))return false;
    if(h.step==="lift"||h.step==="return"){
      if(p.y-park.y>=0.072 && Math.hypot(p.x-park.x,p.z-park.z)<0.035)
        h.step=h.step==="return"?"reseat":s.id==="prep-knife"?"work":"scoop";
      return false;
    }
    if(h.step==="reseat"){
      if(p.distanceTo(park)<=0.006&&kq(s.accepted).angleTo(kq(s.park))<0.04)h.step="clear";
      return false;
    }
    const work=this.geometry.foodPoint(a.id,h.component,h.ordinal,h.step==="pour");
    if(h.step==="work"){
      const edge=new Line3(s.tool.socketWorld("blade_heel",new Vector3()),s.tool.socketWorld("blade_tip",new Vector3()));
      if(f.gesture==="chop"&&edge.closestPointToPoint(work,true,new Vector3()).distanceTo(work)<0.019)h.contactAt=f.time_s;
      const cutting=f.gesture==="chop"&&f.time_s-h.contactAt<0.50;
      if(cutting&&b.remainingWorkS(a)<=0.30){h.step="return";return false;}
      return cutting;
    }
    const rim=s.tool.socketWorld("pour_target",new Vector3());
    const bowlNormal=new Vector3(0,1,0).transformDirection(s.tool.mesh.matrixWorld);
    const onSource=h.step==="scoop";
    const touches=rim.distanceTo(work)<(onSource?0.026:0.035) && (onSource?bowlNormal.y>0.76:bowlNormal.y<0.59);
    const command=h.command;
    if(!touches&&command&&f.time_s-command.at>0.45&&near(command.target,0.022)&&rim.distanceTo(work)>0.022){
      // Between stations the settled wrist pitch changes. Correct the actual rim error once the pinch is on its
      // prior command. Only the new target changes; metal and hand still traverse a real, accepted trajectory.
      const correction=work.clone().sub(rim).clampLength(0,0.075);
      command.target.add(correction);command.revision++;command.at=f.time_s;
    }
    if(touches){
      if(onSource){h.step="pour";h.contactAt=f.time_s;}
      else if(b.servePortion(h.component,h.ordinal)){
        if(a.id==="serve")h.component=h.component==="soup"?"pasta":"soup";
        h.ordinal=b.portionsServed(h.component);
        h.step=h.ordinal>=25?"return":"scoop";
        h.contactAt=f.time_s;
      }
    }
    return Number.isFinite(h.contactAt) && b.remainingWorkS(a)>0.30;
  }

  /** Registered as the worker's carried mesh; start is the previously accepted metal pose, never an unconstrained hand. */
  physical(proposals:readonly StaffMotionProposal[]) {
    return Object.values(this.slots).map(s=>{
      const h=s.hold, holder=h&&isHeld(h.step)?h.worker:null;
      const proposal=holder?proposals.find(p=>p.staff_id===holder):undefined;
      let motion:LinkMotion|undefined;
      if(proposal&&h){
        const to=s.tool.heldMotion(proposal,useOf(s),h.step==="work"?this.geometry.boardY():undefined).to;
        const rot=h.step==="lift"||h.step==="return"||h.step==="reseat"?kq(s.park):kq(to);
        const turn=kq(s.accepted).rotateTowards(rot,3.4*proposal.dt_s);
        to.q=[turn.x,turn.y,turn.z,turn.w];motion={from:s.accepted,to};
      }
      return {id:s.id,mesh:s.tool.mesh,holder,motion};
    });
  }
  accept(id:string,pose:RigidPose) {
    if(id!=="prep-knife"&&id!=="service-ladle")return false;
    const s=this.slots[id];s.accepted=pose;s.tool.applyPose(pose);return true;
  }
}
