import { BoxGeometry, CylinderGeometry, Group, InstancedMesh, Matrix4, Mesh, MeshStandardMaterial, Object3D, Quaternion, SphereGeometry, Vector3 } from "three";
import { minestroneIngredients, type MealRole } from "./meal_service";
import { kitchenLocalPoseFromThreeMatrix, type LinkMotion, type RigidPose } from "./spatial_contacts";

type Phase = "approach" | "seat" | "tilt" | "drain" | "lower" | "parked";
type Piece = {kind:number; matrix:Matrix4; flightMatrix:Matrix4;start:Vector3; position:Vector3; velocity:Vector3; speed:number;
  state:"tray"|"air"|"pot"|"spill"; fraction:number};
export interface VegetableTransfer {
  /** New crossings this tick and lifetime totals, in kg. Remaining counts everything still outside the pot. */
  enteredKg:number;spilledKg:number;receivedKg:number;spilledTotalKg:number;remainingKg:number;
  onTrayKg:number;airborneKg:number;complete:boolean;
}
const up=new Vector3(0,1,0),unit=new Vector3(1,1,1);
const pivotLocal=new Vector3(0.077,-0.009,0),backX=-0.097,backZ=0.076;
const rampStart=0.072,rampEnd=0.156,boardTop=0.028,rampTop=0.062;
const maxPitch=1.21, gravity=9.80665;
// Assumptions for damp chopped vegetables sliding on the board and stainless lip.
const staticFriction=0.38,slidingFriction=0.27;
const steel=new MeshStandardMaterial({color:0xaab9bf,metalness:0.76,roughness:0.35});
const v=(p:RigidPose)=>new Vector3(p.p[0],p.p[2],-p.p[1]);
const surface=(x:number)=>boardTop+Math.max(0,Math.min(1,(x-rampStart)/(rampEnd-rampStart)))*(rampTop-boardTop);
/** The FrankenSim catalog builds a 20-sided inner wall at 95.5% of the outer radius. */
export function stockpotOpening(pot:Object3D,size:"8qt"|"20qt"){
  let body:Mesh|undefined;
  pot.traverse(n=>{if(n instanceof Mesh&&n.material.name==="brushed_ss304"&&!n.name.toLowerCase().includes("lid")&&!body)body=n;});
  const lid=pot.getObjectByName("asset_nsf_stockpot_"+size+"_lid");
  if(!body||!lid)throw new Error("Missing catalog stockpot body or lid: "+size);
  body.geometry.computeBoundingBox();body.updateWorldMatrix(true,false);
  const bounds=body.geometry.boundingBox!,middle=bounds.getCenter(new Vector3());
  const mouth=body.localToWorld(new Vector3(middle.x,bounds.max.y,middle.z));
  const fixtureFloor=body.localToWorld(new Vector3(middle.x,bounds.min.y,middle.z)).y;
  const radius=(bounds.max.x-bounds.min.x)/2;
  return {body,mouth,fixtureFloor,radius,lid,apothem:radius*0.955*Math.cos(Math.PI/20)};
}
function rail(root:Object3D,a:Vector3,b:Vector3,d:number,name:string){
  const axis=b.clone().sub(a),m=new Mesh(new CylinderGeometry(d/2,d/2,axis.length(),12),steel);
  m.name=name;m.position.copy(a).lerp(b,0.5);m.quaternion.setFromUnitVectors(up,axis.normalize());root.add(m);
}

/** The removable sloped chute bridges the existing retaining wall only on the diced carrier. */
export function fitVegetableChute(diced:Group){
  const run=rampEnd-rampStart,rise=rampTop-boardTop;
  const ramp=new Mesh(new BoxGeometry(Math.hypot(run,rise),0.003,0.195),steel);
  ramp.name="diced vegetable pour chute";ramp.rotation.z=Math.atan2(rise,run);
  ramp.position.set((rampStart+rampEnd)/2,(boardTop+rampTop)/2-0.0015,0);diced.add(ramp);
  for(const side of [-1,1])rail(diced,new Vector3(rampStart,boardTop+0.008,side*0.095),
    new Vector3(rampEnd,rampTop+0.008,side*0.067),0.009,"chute guide");
}

/** The rack receives the original carrier on a transverse front roller and two rear pads.
 * The live hand supplies each angular increment; the scene's swept solver accepts or clips that proposal. */
export class VegetablePour {
  readonly rack=new Group();
  readonly piecesInWorld=new Group();
  private phase:Phase="approach";
  private readonly pieces:Piece[]=[];
  private readonly source:InstancedMesh[]=[];
  private readonly falling:InstancedMesh[]=[];
  private readonly mouth:Vector3;
  private readonly aperture:number;
  private readonly potBottom:number;
  private readonly lid:Object3D;
  private readonly fulcrum:Vector3;
  private readonly upright:Quaternion;
  private readonly fixtureFloor:number;
  private supported?:{pivot:Vector3;localPivot:Vector3;rotation:Quaternion;arm:Vector3;axis:Vector3;radial:Vector3;pinchOffset:Vector3};
  private initialKg=0;
  private received=0;
  private spilled=0;
  private lastRole?:MealRole;
  private startedEmpty=false;

  constructor(private readonly tray:Object3D,diced:Group,pot:Object3D,yaw:number){
    const opening=stockpotOpening(pot,"20qt");
    this.mouth=opening.mouth;this.lid=opening.lid;this.fixtureFloor=opening.fixtureFloor;
    this.potBottom=this.fixtureFloor+0.012;this.aperture=opening.apothem;
    this.upright=new Quaternion().setFromAxisAngle(up,yaw);
    this.rack.name="stockpot vegetable tipping rest";this.rack.position.copy(this.mouth);this.rack.quaternion.copy(this.upright);
    const radius=opening.radius,front=-0.144,h=0.070;
    const rollerCentre=new Vector3(front,h,0);
    this.fulcrum=rollerCentre.clone().applyQuaternion(this.upright).add(this.mouth);
    const roller=new Mesh(new CylinderGeometry(0.009,0.009,0.058,24),steel);
    roller.name="transverse tipping roller";roller.rotation.x=Math.PI/2;roller.position.copy(rollerCentre);this.rack.add(roller);
    // The roller pins run in two side cheeks. The rear pads and roller support the empty tray after return.
    const rear=front+backX-pivotLocal.x;
    for(const z of [-backZ,backZ]){
      const rimX=-Math.sqrt(radius**2-z*z);
      rail(this.rack,new Vector3(rimX,-0.028,z),new Vector3(rimX,h-0.047,z),0.012,"rim clamp");
      rail(this.rack,new Vector3(rimX,h-0.047,z),new Vector3(front,h-0.036,0),0.008,"front support");
      rail(this.rack,new Vector3(rimX,h-0.047,z),new Vector3(rear,h-0.047,z),0.010,"rear support");
      rail(this.rack,new Vector3(rear,h-0.047,z),new Vector3(rear,h-0.004,z),0.008,"rear pad stud");
      const pad=new Mesh(new SphereGeometry(0.009,12,8),steel);
      pad.position.set(rear,h,z);pad.name="rear supporting pad";this.rack.add(pad);
    }
    for(const side of [-1,1]){
      rail(this.rack,new Vector3(front,h,side*0.028),new Vector3(front,h,side*0.039),0.007,"roller axle");
      rail(this.rack,new Vector3(front,h-0.036,0),new Vector3(front,h-0.004,side*0.037),0.008,"bearing cheek");
    }
    const weights=[minestroneIngredients.carrotKg,minestroneIngredients.zucchiniKg+minestroneIngredients.spinachKg,
      minestroneIngredients.celeryKg,minestroneIngredients.onionKg+minestroneIngredients.cabbageKg];
    const total=weights.reduce((sum,w)=>sum+w);
    for(const node of diced.children){
      if(!(node instanceof InstancedMesh))continue;
      const kind=this.source.length;this.source.push(node);
      const flying=new InstancedMesh(node.geometry,node.material,node.count);
      flying.name="falling diced vegetables";flying.count=0;flying.frustumCulled=false;
      this.falling.push(flying);this.piecesInWorld.add(flying);
      for(let i=0;i<node.count;i++){
        const m=new Matrix4();node.getMatrixAt(i,m);
        const p=new Vector3().setFromMatrixPosition(m);p.y=Math.max(p.y,surface(p.x)+0.009);
        this.pieces.push({kind,matrix:m,flightMatrix:new Matrix4(),start:p,position:p.clone(),velocity:new Vector3(),speed:0,state:"tray",
          fraction:weights[kind]!/total/node.count});
      }
    }
    if(this.source.length!==weights.length||this.pieces.length!==96)throw new Error("Catalog carrier is missing a chopped vegetable group");
  }
  reset(){
    this.phase="approach";this.supported=undefined;this.lastRole=undefined;
    this.received=this.spilled=this.initialKg=0;this.startedEmpty=false;
    for(const p of this.pieces){p.position.copy(p.start);p.velocity.set(0,0,0);p.state="tray";p.speed=0;}
    this.render();
  }
  get complete(){return this.phase==="parked";}
  get stationed(){return this.complete||this.startedEmpty;}
  get onTray(){return this.startedEmpty?0:this.pieces.reduce((n,p)=>n+Number(p.state==="tray"),0);}
  carriedKg(beforePour:number){
    if(this.startedEmpty)return 0;
    return this.initialKg?this.initialKg*this.pieces.reduce((sum,p)=>sum+(p.state==="tray"?p.fraction:0),0):beforePour;
  }
  /** An explicit prepared opening starts with a clean upright carrier on its solid rack. */
  stockEmpty(){
    if(this.startedEmpty)return;
    this.startedEmpty=true;
    for(const m of [...this.source,...this.falling])m.count=0;
  }
  parkedPose():RigidPose{
    const p=pivotLocal.clone().applyQuaternion(this.upright).negate().add(this.fulcrum).addScaledVector(up,0.0015);
    return kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p,this.upright,unit));
  }
  private handle(role:MealRole){
    const socket=this.tray.getObjectByName(role==="cook"?"meal_grip_cook":"meal_grip");
    if(!socket)throw new Error("Missing vegetable carrier handle");return socket;
  }
  private currentAngle(){
    const s=this.supported;if(!s)return 0;
    const arm=this.handle(this.lastRole!).getWorldPosition(new Vector3()).sub(s.pivot);
    return Math.atan2(arm.y,arm.dot(s.radial))-Math.atan2(s.arm.y,s.arm.dot(s.radial));
  }
  private raised(angle:number){
    const s=this.supported!;
    return s.arm.clone().applyAxisAngle(s.axis,angle).add(s.pivot);
  }
  plan(role:MealRole){
    const grip=this.handle(role),stancePoint=grip.position.clone().sub(pivotLocal).applyQuaternion(this.upright).add(this.fulcrum);
    let target=stancePoint.clone(),key:string=this.phase;
    // Correct the actual grip-to-fulcrum offset; a transported tray can arrive with a small yaw deviation.
    if(this.phase==="approach"||this.phase==="seat"){
      const d=this.fulcrum.clone().sub(this.tray.localToWorld(pivotLocal.clone()));
      target=grip.getWorldPosition(new Vector3()).add(d);
      target.y+=this.phase==="approach"?0.075:-0.003;
    }else if(this.supported){
      const angle=this.currentAngle();
      // A cook receives discrete FK targets. Advancing the key near each accepted waypoint avoids
      // continuously restarting staff dispatch, or leaving a cook holding only the first few degrees.
      const increment=0.105;
      const next=this.phase==="drain"?angle:this.phase==="lower"||this.phase==="parked"
        ?Math.max(0,Math.floor((angle-0.026)/increment)*increment)
        :Math.min(maxPitch,Math.ceil((angle+0.026)/increment)*increment);
      target=this.raised(next);if(this.phase==="tilt"||this.phase==="lower")key+="/"+next.toFixed(3);
    }
    return {phase:this.phase,key,target,stancePoint};
  }
  motion(grip:LinkMotion,role:MealRole,dt:number):LinkMotion|null{
    const s=this.supported;
    if(!s)return null;
    const accepted=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
    const from=this.handle(role).getWorldPosition(new Vector3()),pinch=v(grip.from).sub(s.pinchOffset);
    if(role!==this.lastRole||dt<=0||this.phase==="parked"||pinch.distanceTo(from)>0.032)return {from:accepted,to:accepted};
    // When the hand reaches a waypoint before the loaded carrier, its observed absolute position
    // continues to supply torque while the rate-limited, swept carrier catches up.
    const arm=v(grip.to).sub(s.pinchOffset).sub(s.pivot),a=this.currentAngle();
    const proposed=Math.atan2(arm.y,arm.dot(s.radial))-Math.atan2(s.arm.y,s.arm.dot(s.radial));
    const next=Math.max(0,Math.min(maxPitch,Math.min(a+1.35*dt,Math.max(a-1.35*dt,proposed))));
    const q=new Quaternion().setFromAxisAngle(s.axis,next).multiply(s.rotation);
    const p=s.localPivot.clone().applyQuaternion(q).negate().add(s.pivot);
    return {from:accepted,to:kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p,q,unit))};
  }
  /** Called once after the physical solver has applied the shared accepted hand/tray fraction. */
  observe(dt:number,availableKg:number,role:MealRole,acceptedPinch:Vector3):VegetableTransfer{
    if(!Number.isFinite(dt)||dt<0||dt>0.25||!Number.isFinite(availableKg)||availableKg<0)
      throw new RangeError("Invalid vegetable pour step");
    if(this.initialKg&&Math.abs(this.initialKg-availableKg)>1e-8)throw new Error("The initial vegetable load changed during transfer");
    const before=this.received,loss=this.spilled;
    const grip=this.handle(role).getWorldPosition(new Vector3()),pivot=this.tray.localToWorld(pivotLocal.clone());
    const q=this.tray.getWorldQuaternion(new Quaternion()),held=grip.distanceTo(acceptedPinch)<0.032;
    const xy=Math.hypot(pivot.x-this.fulcrum.x,pivot.z-this.fulcrum.z);
    if(!this.startedEmpty&&held&&dt>0&&availableKg>0){
      if(this.phase==="approach"&&xy<0.020&&Math.abs(pivot.y-this.fulcrum.y-0.075)<0.025)this.phase="seat";
      if(this.phase==="seat"&&xy<0.010&&Math.abs(pivot.y-this.fulcrum.y)<0.0019&&q.angleTo(this.upright)<0.15){
        this.initialKg=availableKg;this.lastRole=role;
        // Tip straight down the chute. The cook's lateral bail offset stays constant along
        // the transverse hinge axis, so one side of the carrier cannot drop into the rim.
        const arm=grip.clone().sub(this.fulcrum),radial=new Vector3(-1,0,0).applyQuaternion(q);radial.y=0;radial.normalize();
        // The world-space bearing centre is fixed. Capture its actual local coordinate including
        // the contact skin. Rotating about a vertically offset nominal centre pinches the steel on descent.
        this.supported={pivot:this.fulcrum.clone(),localPivot:this.tray.worldToLocal(this.fulcrum.clone()),
          rotation:q,arm,radial,axis:radial.clone().cross(up).normalize(),pinchOffset:acceptedPinch.clone().sub(grip)};
        this.phase="tilt";
      }
    }
    if(this.supported&&dt>0&&this.phase!=="parked"){
      const angle=this.currentAngle();
      const heldForDrain=this.phase==="drain";
      const steps=Math.ceil(dt*120);
      for(let i=0;i<steps;i++)this.advanceFood(dt/steps,held&&xy<0.015);
      if(this.phase==="tilt"&&(angle>=maxPitch-0.018||this.pieces.every(p=>p.state!=="tray")))this.phase="drain";
      if(heldForDrain&&this.pieces.every(p=>p.state==="pot"))this.phase="lower";
      if(this.phase==="lower"&&held&&angle<0.018&&this.supportedAtRest())this.phase="parked";
      this.render();
    }
    const onTrayKg=this.carriedKg(availableKg);
    return {enteredKg:this.received-before,spilledKg:this.spilled-loss,receivedKg:this.received,spilledTotalKg:this.spilled,
      remainingKg:Math.max(0,availableKg-this.received),onTrayKg,
      airborneKg:Math.max(0,availableKg-this.received-this.spilled-onTrayKg),complete:this.complete};
  }
  private supportedAtRest(){
    const p=this.tray.localToWorld(pivotLocal.clone());
    if(p.distanceTo(this.fulcrum)>0.012)return false;
    for(const z of [-backZ,backZ]){
      const rear=this.tray.localToWorld(new Vector3(backX,0,z));
      const pad=new Vector3(backX-pivotLocal.x,0.009,z).applyQuaternion(this.upright).add(this.fulcrum);
      if(rear.distanceTo(pad)>0.013||Math.abs(rear.y-pad.y)>0.005)return false;
    }
    return true;
  }
  private advanceFood(dt:number,supported:boolean){
    const rot=this.tray.getWorldQuaternion(new Quaternion()),g=new Vector3(0,-gravity,0).applyQuaternion(rot.clone().invert());
    for(const p of this.pieces){
      if(p.state==="tray"){
        if(!supported)continue;
        const slope=p.position.x>=rampStart?(rampTop-boardTop)/(rampEnd-rampStart):0,length=Math.hypot(1,slope);
        const drive=(g.x+g.y*slope)/length,normal=Math.max(0,(g.x*slope-g.y)/length);
        if(p.speed<=0&&drive<=staticFriction*normal)continue;
        p.speed=Math.max(0,p.speed+(drive-slidingFriction*normal)*dt);
        p.position.x+=p.speed*dt/length;
        p.position.y=surface(p.position.x)+0.009;
        const span=0.090-0.030*Math.max(0,Math.min(1,(p.position.x-rampStart)/(rampEnd-rampStart)));
        p.position.z=Math.max(-span,Math.min(span,p.position.z+0.5*g.z*dt*dt));
        if(p.position.x<rampEnd)continue;
        p.flightMatrix.multiplyMatrices(this.tray.matrixWorld,p.matrix);
        this.tray.localToWorld(p.position);
        p.velocity.set(1,slope,0).normalize().applyQuaternion(rot).multiplyScalar(p.speed);
        p.state="air";
      }else{
        const old=p.position.clone(),dy=p.velocity.y*dt-0.5*gravity*dt*dt;
        p.position.addScaledVector(p.velocity,dt);p.position.y=old.y+dy;p.velocity.y-=gravity*dt;
        if(p.state==="air"&&old.y>=this.mouth.y&&p.position.y<this.mouth.y){
          const at=old.clone().lerp(p.position,(old.y-this.mouth.y)/(old.y-p.position.y));
          const radius=Math.hypot(at.x-this.mouth.x,at.z-this.mouth.z);
          if(!this.lid.visible&&radius+0.016<=this.aperture){p.state="pot";this.received+=p.fraction*this.initialKg;}
          else {p.state="spill";this.spilled+=p.fraction*this.initialKg;}
        }
        const onLid=p.state==="spill"&&this.lid.visible&&Math.hypot(p.position.x-this.mouth.x,p.position.z-this.mouth.z)<this.aperture;
        const bottom=p.state==="pot"?this.potBottom+0.009:onLid?this.mouth.y+0.025:this.fixtureFloor+0.009;
        if(p.state==="pot"){
          const d=new Vector3(p.position.x-this.mouth.x,0,p.position.z-this.mouth.z),limit=this.aperture-0.017;
          if(d.lengthSq()>limit*limit){d.setLength(limit);p.position.x=this.mouth.x+d.x;p.position.z=this.mouth.z+d.z;p.velocity.x=p.velocity.z=0;}
        }
        if(p.position.y<bottom){p.position.y=bottom;p.velocity.set(0,0,0);}
      }
    }
  }
  private render(){
    for(const m of [...this.source,...this.falling])m.count=0;
    this.piecesInWorld.updateWorldMatrix(true,false);
    const inverse=this.piecesInWorld.matrixWorld.clone().invert(),transform=new Matrix4();
    for(const p of this.pieces){
      const m=p.state==="tray"?this.source[p.kind]!:this.falling[p.kind]!;
      if(p.state==="tray")transform.copy(p.matrix).setPosition(p.position);
      else transform.copy(p.flightMatrix).setPosition(p.position).premultiply(inverse);
      m.setMatrixAt(m.count++,transform);
    }
    for(const m of [...this.source,...this.falling]){m.instanceMatrix.needsUpdate=true;m.computeBoundingSphere();}
  }
}
