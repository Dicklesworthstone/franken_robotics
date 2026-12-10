import { BufferGeometry, CylinderGeometry, Float32BufferAttribute, Group, InstancedMesh, Matrix4, Mesh, MeshStandardMaterial, Object3D, Quaternion, SphereGeometry, Vector3 } from "three";
import { minestroneIngredients, type MealRole } from "./meal_service";
import { StockpotInlet, stockpotOpening } from "./meal_pot_filler";
import { kitchenLocalPoseFromThreeMatrix, solidGap, type LinkMotion, type RigidPose, type SpatialContactWorld } from "./spatial_contacts";

type Phase = "approach" | "seat" | "tilt" | "drain" | "lower" | "parked";
type Piece = {kind:number; matrix:Matrix4; flightMatrix:Matrix4;start:Vector3; position:Vector3; velocity:Vector3; speed:number;
  radius:number; flatHeight:number; slopeHeight:number; restHeight:number;
  state:"tray"|"air"|"miss"|"pot"|"spill"; fraction:number};
export interface VegetableTransfer {
  /** New crossings this tick and lifetime totals, in kg. Remaining counts everything still outside the pot. */
  enteredKg:number;spilledKg:number;receivedKg:number;spilledTotalKg:number;remainingKg:number;
  onTrayKg:number;airborneKg:number;complete:boolean;
}
const up=new Vector3(0,1,0),unit=new Vector3(1,1,1);
const pivotLocal=new Vector3(0.077,-0.009,0),backX=-0.063,backZ=0.076;
// The GN 1/3 side wall spans x=80–88 mm and reaches y=52 mm. The
// removable chute clears that steel across its entire 3 mm sheet thickness.
const rampStart=-0.025,rampEnd=0.114,boardTop=0.028,rampTop=0.068;
const rampSlope=(rampTop-boardTop)/(rampEnd-rampStart);
const guideStart=0.057,entryHalfWidth=0.150,lipHalfWidth=0.094,guideRadius=0.0045;
// Keep both feet in the same reachable position while the seated load turns.
// Stepping up to the rear pads brings the unused left hand down on the bracket.
export const VEGETABLE_POUR_COOK_STANCE={reachM:0.60, shoulderM:-0.16} as const;
const maxPitch=1.21, maxPitchRate=1.35, gravity=9.80665;
// Assumptions for damp chopped vegetables sliding on the board and stainless lip.
const staticFriction=0.38,slidingFriction=0.27;
const steel=new MeshStandardMaterial({color:0xaab9bf,metalness:0.76,roughness:0.35});
const v=(p:RigidPose)=>new Vector3(p.p[0],p.p[2],-p.p[1]);
type CarrierContact = {world:SpatialContactWorld; carrier:string; holder:string; baseShape:number};
const surface=(x:number)=>boardTop+Math.max(0,Math.min(1,(x-rampStart)/(rampEnd-rampStart)))*(rampTop-boardTop);
const chuteHalfWidth=(x:number)=>entryHalfWidth+(lipHalfWidth-entryHalfWidth)*
  Math.max(0,Math.min(1,(x-guideStart)/(rampEnd-guideStart)));
function restingHeight(x:number,flatHeight:number,slopeHeight:number){
  return boardTop+Math.max(flatHeight,rampSlope*(x-rampStart)+slopeHeight);
}
export { stockpotOpening } from "./meal_pot_filler";
function rail(root:Object3D,a:Vector3,b:Vector3,d:number,name:string){
  const axis=b.clone().sub(a),m=new Mesh(new CylinderGeometry(d/2,d/2,axis.length(),12),steel);
  m.name=name;m.position.copy(a).lerp(b,0.5);m.quaternion.setFromUnitVectors(up,axis.normalize());root.add(m);
}

/** The removable sloped chute bridges the existing retaining wall only on the diced carrier. */
export function fitVegetableChute(diced:Group){
  const run=rampEnd-rampStart,rise=rampTop-boardTop;
  const depth=0.003*Math.hypot(run,rise)/run,vertices:number[]=[],triangles:number[]=[];
  for(const x of [rampStart,guideStart,rampEnd]){
    const w=chuteHalfWidth(x),y=surface(x);
    vertices.push(x,y,-w,x,y,w,x,y-depth,-w,x,y-depth,w);
  }
  const quad=(a:number,b:number,c:number,d:number)=>triangles.push(a,b,c,a,c,d);
  for(const i of [0,4]){
    quad(i,i+1,i+5,i+4);quad(i+2,i+6,i+7,i+3);
    quad(i,i+4,i+6,i+2);quad(i+1,i+3,i+7,i+5);
  }
  quad(0,2,3,1);quad(8,9,11,10);
  const sheet=new BufferGeometry();
  sheet.setAttribute("position",new Float32BufferAttribute(vertices,3));sheet.setIndex(triangles);sheet.computeVertexNormals();
  const ramp=new Mesh(sheet,steel);ramp.name="diced vegetable pour chute";diced.add(ramp);
  for(const side of [-1,1]){
    const edge=(x:number)=>new Vector3(x,surface(x)+0.008,side*chuteHalfWidth(x));
    rail(diced,edge(rampStart),edge(guideStart),2*guideRadius,"chute guide");
    rail(diced,edge(guideStart),edge(rampEnd),2*guideRadius,"chute guide");
  }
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
  private readonly inlet:StockpotInlet;
  private readonly opening:ReturnType<typeof stockpotOpening>;
  private readonly fulcrum:Vector3;
  private readonly upright:Quaternion;
  private readonly fixtureFloor:number;
  private readonly rearPads:Mesh[]=[];
  private rearSeat?:{holder:string;role:MealRole;pivot:Vector3;axis:Vector3;travel:number;pinchOffset:Vector3};
  private bearingContacts:(()=>void)[]=[];
  private supported?:{holder:string;pivot:Vector3;localPivot:Vector3;rotation:Quaternion;arm:Vector3;axis:Vector3;radial:Vector3;pinchOffset:Vector3};
  private initialKg=0;
  private received=0;
  private spilled=0;
  private lastRole?:MealRole;
  private observedStep=0;
  private startedEmpty=false;

  constructor(private readonly tray:Object3D,diced:Group,pot:Object3D,yaw:number){
    const opening=stockpotOpening(pot,"20qt");
    this.opening=opening;this.inlet=new StockpotInlet(pot,opening);
    this.mouth=opening.mouth;this.fixtureFloor=opening.fixtureFloor;this.aperture=opening.apothem;
    this.upright=new Quaternion().setFromAxisAngle(up,yaw);
    this.rack.name="stockpot vegetable tipping rest";this.rack.position.copy(this.mouth);this.rack.quaternion.copy(this.upright);
    const radius=opening.radius,front=-radius-0.009,h=0.070;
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
      this.rearPads.push(pad);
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
      node.geometry.computeBoundingSphere();
      node.geometry.computeBoundingBox();
      const flying=new InstancedMesh(node.geometry,node.material,node.count);
      flying.name="falling diced vegetables";flying.count=0;flying.frustumCulled=false;
      this.falling.push(flying);this.piecesInWorld.add(flying);
      for(let i=0;i<node.count;i++){
        const m=new Matrix4();node.getMatrixAt(i,m);
        const half=node.geometry.boundingBox!.max,e=m.elements;
        const above=(s:number)=>Math.abs(s*e[0]-e[1])*half.x+Math.abs(s*e[4]-e[5])*half.y+
          Math.abs(s*e[8]-e[9])*half.z;
        const flatHeight=above(0),slopeHeight=above(rampSlope),p=new Vector3().setFromMatrixPosition(m);
        p.y=Math.max(p.y,restingHeight(p.x,flatHeight,slopeHeight));
        this.pieces.push({kind,matrix:m,flightMatrix:new Matrix4(),start:p,position:p.clone(),velocity:new Vector3(),speed:0,state:"tray",
          radius:node.geometry.boundingSphere!.radius,flatHeight,slopeHeight,restHeight:0,
          fraction:weights[kind]!/total/node.count});
      }
    }
    if(this.source.length!==weights.length||this.pieces.length!==96)throw new Error("Catalog carrier is missing a chopped vegetable group");
    // Seat the first visible dice on the same board and sloped chute as the
    // carried masses, including the frame before the first tilt.
    this.render();
  }
  reset(){
    this.releaseGrip();
    this.phase="approach";this.supported=undefined;this.lastRole=undefined;this.observedStep=0;
    this.received=this.spilled=this.initialKg=0;this.startedEmpty=false;
    for(const p of this.pieces){p.position.copy(p.start);p.velocity.set(0,0,0);p.state="tray";p.speed=0;}
    this.render();
  }
  get complete(){return this.phase==="parked";}
  get stationed(){return this.complete||this.startedEmpty;}
  get onTray(){return this.startedEmpty?0:this.pieces.reduce((n,p)=>n+Number(p.state==="tray"),0);}
  /** Only dice still resting on the tray contribute to its mass and local first moment [kg·m]. */
  carriedKg(beforePour:number,firstMoment?:Vector3){
    if(this.startedEmpty)return 0;
    if(!this.initialKg&&!firstMoment)return beforePour;
    const batchKg=this.initialKg||beforePour;
    let retainedFraction=0,retainedCount=0;
    for(const p of this.pieces)if(p.state==="tray"){
      firstMoment?.addScaledVector(p.position,p.fraction*batchKg);
      retainedFraction+=p.fraction;
      retainedCount++;
    }
    return retainedCount===this.pieces.length?batchKg:batchKg*retainedFraction;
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
  /** Match the surveyed bearing centres to the steel currently registered as a fixed fixture. */
  private seatContacts(contact:CarrierContact){
    const {world,carrier,baseShape}=contact;
    if(!world.hasAgent(carrier))return;
    const base=world.agentSolids(carrier).find(s=>s.link==="body"&&s.shape===baseShape);
    if(!base)return;
    const at=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
    const parts=world.fixtureSolids("vessel:soup-tipping-rest");
    const gapAt=(centre:Vector3)=>{
      const part=parts.find(({aabb:b})=>Math.hypot((b[0]!+b[3]!)/2-centre.x,
        (b[1]!+b[4]!)/2+centre.z,(b[2]!+b[5]!)/2-centre.y)<1e-5);
      if(!part)return;
      const gap=solidGap(base.solid,at,part.solid,null);
      if(gap.n[2]>.88&&gap.gap>=-1e-7)return {gap:gap.gap,shape:part.shape};
    };
    const front=gapAt(this.fulcrum);
    if(front===undefined)return;
    const rear=this.rearPads.flatMap(pad=>{
      const pivot=pad.getWorldPosition(new Vector3()),witness=gapAt(pivot);
      return witness&&witness.gap<=world.skin?[{pivot,...witness}]:[];
    }).sort((a,b)=>a.gap-b.gap);
    return {front:front.gap,rollerShape:front.shape,rear};
  }
  releaseGrip(){
    this.rearSeat=undefined;
    for(const release of this.bearingContacts)release();
    this.bearingContacts.length=0;
  }
  plan(role:MealRole){
    const grip=this.handle(role),stancePoint=grip.position.clone().sub(pivotLocal).applyQuaternion(this.upright).add(this.fulcrum);
    let target=stancePoint.clone(),key:string=this.phase;
    // Correct the actual grip-to-fulcrum offset; a transported tray can arrive with a small yaw deviation.
    if(this.rearSeat){
      const s=this.rearSeat;
      target=grip.getWorldPosition(new Vector3()).sub(s.pivot).applyAxisAngle(s.axis,s.travel).add(s.pivot);
      key="seat/rear-pad";
    }else if(this.phase==="approach"||this.phase==="seat"){
      const d=this.fulcrum.clone().sub(this.tray.localToWorld(pivotLocal.clone()));
      target=grip.getWorldPosition(new Vector3()).add(d);
      target.y+=this.phase==="approach"?0.075:-0.003;
    }else if(this.supported){
      const angle=this.currentAngle();
      // Staff dispatch needs discrete FK targets. Keep each cook waypoint inside
      // the bearing's per-step angular travel so the hand stays seated on the grip.
      const increment=role==="cook"&&this.observedStep>0 ? Math.min(.105,.5*maxPitchRate*this.observedStep) : .105;
      const advance=Math.min(.026,increment*.25);
      const next=this.phase==="drain"?angle:this.phase==="lower"||this.phase==="parked"
        ?Math.max(0,Math.floor((angle-advance)/increment)*increment)
        :Math.min(maxPitch,Math.ceil((angle+advance)/increment)*increment);
      target=this.raised(next);if(this.phase==="tilt"||this.phase==="lower")key+="/"+next.toFixed(3);
    }
    return {phase:this.phase,key,target,stancePoint};
  }
  motion(grip:LinkMotion,role:MealRole,dt:number,holder:string):LinkMotion|null{
    if(this.rearSeat){
      const seat=this.rearSeat,from=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
      const handle=this.handle(role).getWorldPosition(new Vector3());
      if(holder!==seat.holder||role!==seat.role||dt<=0||v(grip.from).sub(seat.pinchOffset).distanceTo(handle)>.032)return {from,to:from};
      const arm=handle.sub(seat.pivot).projectOnPlane(seat.axis);
      const target=v(grip.to).sub(seat.pinchOffset).sub(seat.pivot).projectOnPlane(seat.axis);
      const turn=Math.atan2(seat.axis.dot(arm.clone().cross(target)),arm.dot(target));
      const angle=Math.max(0,Math.min(turn,seat.travel,maxPitchRate*dt));
      const dq=new Quaternion().setFromAxisAngle(seat.axis,angle);
      const q=dq.clone().multiply(this.tray.getWorldQuaternion(new Quaternion()));
      const p=v(from).sub(seat.pivot).applyQuaternion(dq).add(seat.pivot);
      return {from,to:kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p,q,unit))};
    }
    const s=this.supported;
    if(!s)return null;
    const accepted=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
    const from=this.handle(role).getWorldPosition(new Vector3()),pinch=v(grip.from).sub(s.pinchOffset);
    if(holder!==s.holder||role!==this.lastRole||dt<=0||this.phase==="parked"||pinch.distanceTo(from)>0.032)return {from:accepted,to:accepted};
    // When the hand reaches a waypoint before the loaded carrier, its observed absolute position
    // continues to supply torque while the rate-limited, swept carrier catches up.
    const arm=v(grip.to).sub(s.pinchOffset).sub(s.pivot),a=this.currentAngle();
    const proposed=Math.atan2(arm.y,arm.dot(s.radial))-Math.atan2(s.arm.y,s.arm.dot(s.radial));
    const next=Math.max(0,Math.min(maxPitch,Math.min(a+maxPitchRate*dt,Math.max(a-maxPitchRate*dt,proposed))));
    const q=new Quaternion().setFromAxisAngle(s.axis,next).multiply(s.rotation);
    const p=s.localPivot.clone().applyQuaternion(q).negate().add(s.pivot);
    return {from:accepted,to:kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p,q,unit))};
  }
  /** Called once after the physical solver has applied the shared accepted hand/tray fraction. */
  observe(dt:number,availableKg:number,role:MealRole,acceptedPinch:Vector3,contact:CarrierContact|null):VegetableTransfer{
    if(!Number.isFinite(dt)||dt<0||dt>0.25||!Number.isFinite(availableKg)||availableKg<0)
      throw new RangeError("Invalid vegetable pour step");
    if(this.initialKg&&Math.abs(this.initialKg-availableKg)>1e-8)throw new Error("The initial vegetable load changed during transfer");
    if(dt>0)this.observedStep=dt;
    const before=this.received,loss=this.spilled;
    const grip=this.handle(role).getWorldPosition(new Vector3()),pivot=this.tray.localToWorld(pivotLocal.clone());
    const q=this.tray.getWorldQuaternion(new Quaternion()),held=grip.distanceTo(acceptedPinch)<0.032&&
      (!this.supported||this.supported.holder===contact?.holder);
    const xy=Math.hypot(pivot.x-this.fulcrum.x,pivot.z-this.fulcrum.z);
    const aligned=xy<0.010&&q.angleTo(this.upright)<0.15;
    if(this.rearSeat&&(!held||!aligned||this.rearSeat.holder!==contact?.holder||role!==this.rearSeat.role)){
      this.releaseGrip();
    }
    if(!this.startedEmpty&&held&&dt>0&&availableKg>0){
      if(this.phase==="approach"&&xy<0.020&&Math.abs(pivot.y-this.fulcrum.y-0.075)<0.025)this.phase="seat";
      if(this.phase==="seat"&&aligned&&contact){
        const seat=this.seatContacts(contact);
        const rear=seat?.rear[0];
        if(seat&&rear&&seat.front>contact.world.skin){
          const axis=new Vector3(0,0,-1).applyQuaternion(this.upright);
          const lever=this.fulcrum.clone().sub(rear.pivot).cross(up).dot(axis);
          // The spherical pads admit pitch around their shared centreline. Only the wrist's
          // observed angular travel can lower the nose, and the regular swept solver still limits it.
          if(!this.bearingContacts.length){
            // These two machined surfaces must roll through their navigation clearance.
            // Keep the CCD boundary at the steel itself; every other shape pair keeps its clearance.
            this.bearingContacts=seat.rear.map(pad=>contact.world.allowSurfaceContact(
              {agent:contact.carrier,link:"body",shape:contact.baseShape},
              {fixture:"vessel:soup-tipping-rest",shape:pad.shape}));
          }
          this.rearSeat={holder:contact.holder,role,pivot:rear.pivot,axis,travel:Math.atan2(seat.front,Math.abs(lever)),
            pinchOffset:this.rearSeat?.pinchOffset??acceptedPinch.clone().sub(grip)};
        }else {
          this.rearSeat=undefined;
          if(!seat||seat.front>contact.world.skin)this.releaseGrip();
        }
        if(seat&&seat.front<=contact.world.skin&&Math.abs(pivot.y-this.fulcrum.y)<0.0019){
          this.bearingContacts.push(contact.world.allowSurfaceContact(
            {agent:contact.carrier,link:"body",shape:contact.baseShape},
            {fixture:"vessel:soup-tipping-rest",shape:seat.rollerShape}));
          this.initialKg=availableKg;this.lastRole=role;
          // Tip straight down the chute. The cook's lateral bail offset stays constant along
          // the transverse hinge axis, so one side of the carrier cannot drop into the rim.
          const arm=grip.clone().sub(this.fulcrum),radial=new Vector3(-1,0,0).applyQuaternion(q);radial.y=0;radial.normalize();
          // The bearing centre stays fixed, including the actual gap at the accepted pose.
          this.supported={holder:contact.holder,pivot:this.fulcrum.clone(),localPivot:this.tray.worldToLocal(this.fulcrum.clone()),
            rotation:q,arm,radial,axis:radial.clone().cross(up).normalize(),pinchOffset:acceptedPinch.clone().sub(grip)};
          this.phase="tilt";
        }
      }
    }
    if(this.supported&&dt>0&&this.phase!=="parked"){
      this.inlet.update();
      const angle=this.currentAngle();
      const heldForDrain=this.phase==="drain";
      const steps=Math.ceil(dt*120);
      for(let i=0;i<steps;i++)this.advanceFood(dt/steps,held&&xy<0.015);
      if(this.phase==="tilt"&&(angle>=maxPitch-0.018||this.pieces.every(p=>p.state!=="tray")))this.phase="drain";
      if(heldForDrain&&this.pieces.every(p=>p.state==="pot"))this.phase="lower";
      if(this.phase==="lower"&&held&&angle<0.018&&this.supportedAtRest()){
        this.phase="parked";
        this.releaseGrip();
      }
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
        const slope=rampSlope*(p.position.x-rampStart)+p.slopeHeight>=p.flatHeight?rampSlope:0,length=Math.hypot(1,slope);
        const drive=(g.x+g.y*slope)/length,normal=Math.max(0,(g.x*slope-g.y)/length);
        if(p.speed<=0&&drive<=staticFriction*normal)continue;
        p.speed=Math.max(0,p.speed+(drive-slidingFriction*normal)*dt);
        p.position.x+=p.speed*dt/length;
        p.position.y=restingHeight(p.position.x,p.flatHeight,p.slopeHeight);
        const span=chuteHalfWidth(p.position.x)-guideRadius-p.radius;
        p.position.z=Math.max(-span,Math.min(span,p.position.z+0.5*g.z*dt*dt));
        if(p.position.x<rampEnd)continue;
        p.flightMatrix.multiplyMatrices(this.tray.matrixWorld,p.matrix);
        // The emitted diced mesh is a centered box. Keep its actual downward extent after tipping.
        const half=this.source[p.kind]!.geometry.boundingBox!.max, e=p.flightMatrix.elements;
        p.restHeight=Math.abs(e[1])*half.x+Math.abs(e[5])*half.y+Math.abs(e[9])*half.z;
        this.tray.localToWorld(p.position);
        p.velocity.set(1,slope,0).normalize().applyQuaternion(rot).multiplyScalar(p.speed);
        p.state="air";
      }else{
        const old=p.position.clone(),dy=p.velocity.y*dt-0.5*gravity*dt*dt;
        p.position.addScaledVector(p.velocity,dt);p.position.y=old.y+dy;p.velocity.y-=gravity*dt;
        if(p.state==="air"){
          const crossing=this.inlet.traceFood(old,p.position,p.radius*p.flightMatrix.getMaxScaleOnAxis(),dt);
          if(crossing.finished){
            if(crossing.received){p.state="pot";this.received+=p.fraction*this.initialKg;}
            else p.state="miss";
          }
        }
        const lidHeight=p.state==="miss"||p.state==="spill"
          ?this.inlet.lidSupportHeight(p.position.x,p.position.z,old.y+p.restHeight):undefined;
        const bottom=(p.state==="pot"?this.opening.fixtureFloor+0.012:lidHeight??this.fixtureFloor)+p.restHeight;
        if(p.state==="pot"){
          const d=new Vector3(p.position.x-this.mouth.x,0,p.position.z-this.mouth.z),limit=this.aperture-0.017;
          if(d.lengthSq()>limit*limit){d.setLength(limit);p.position.x=this.mouth.x+d.x;p.position.z=this.mouth.z+d.z;p.velocity.x=p.velocity.z=0;}
        }
        if(p.position.y<bottom){
          if(p.state==="air"||p.state==="miss"){p.state="spill";this.spilled+=p.fraction*this.initialKg;}
          p.position.y=bottom;p.velocity.set(0,0,0);
        }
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
