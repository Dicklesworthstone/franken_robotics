import { BufferGeometry, CylinderGeometry, Float32BufferAttribute, Group, InstancedMesh, Matrix4, Mesh, MeshStandardMaterial, Object3D, Quaternion, SphereGeometry, Vector3 } from "three";
import { minestroneIngredients, type MealRole } from "./meal_service";
import { StockpotInlet, stockpotOpening } from "./meal_pot_filler";
import { kitchenLocalPoseFromThreeMatrix, solidGap, type LinkMotion, type RigidPose, type SpatialContactWorld, type Vec3 } from "./spatial_contacts";
import {
  DEFAULT_P50_GRASP_CAPACITY,
  rigidStepKinematics,
  rotateInertiaWorld,
  solveGraspWrench,
  type GraspCapacityLimits,
  type WrenchFailureReason,
  type WrenchFeasibility,
  type WrenchPadContact,
  type WrenchSupportContact,
} from "./pour_wrench";
import type { SymInertia3 } from "./produce_load";
import type { StaffPreset } from "./kitchen_staff";

type Phase = "approach" | "seat" | "release-carry-left" | "acquire-left" | "tilt" | "drain" | "lower" | "release-left" | "parked";
type Piece = {kind:number; matrix:Matrix4; flightMatrix:Matrix4;start:Vector3; position:Vector3; velocity:Vector3; speed:number;
  radius:number; flatHeight:number; slopeHeight:number; restHeight:number;
  state:"tray"|"air"|"miss"|"pot"|"spill"; fraction:number};
export interface PourWrenchContext {
  /** Measured carrier + remaining food dynamics in tray-local kitchen axes. */
  dynamics: { kg: number; comLocalKitchen: Vec3; inertiaLocal: SymInertia3 };
  /** Measured right- and left-hand pad contacts on the tray handles from GraspContacts / SpatialContactWorld. */
  padContacts: readonly WrenchPadContact[];
  /** Measured wrist joint centres in world kitchen axes [m]. */
  wrists: { R?: Vec3; L?: Vec3 };
  /** Optional explicit capacity bounds override (defaults to DEFAULT_P50_GRASP_CAPACITY). */
  capacity?: Partial<GraspCapacityLimits>;
  /** Provenance flag: true when started from a warm-start fit on the tipping rest, false for cold pickup. */
  warmStart?: boolean;
  /** Optional accepted world Three position of the left pinch socket (`pinch_grip_L`), for left-hand staging. */
  leftPinchWorld?: Vector3;
  /** True while the cook's left hand is still on the upper-left free-carry knob and must transfer on the rack. */
  carryLeftHeld?: boolean;
}
export interface VegetableWrenchAudit {
  warmStart: boolean;
  mode: WrenchFeasibility["mode"];
  feasible: boolean;
  reason: WrenchFailureReason;
  evaluatedSteps: number;
  refusedSteps: number;
  slippedSteps: number;
  twoHandSteps: number;
  peakPinchRN: number;
  peakPinchLN: number;
  peakWristRNm: number;
  peakWristLNm: number;
  peakHandForceRN: number;
  peakHandForceLN: number;
  minRollerNormalN: number;
  maxRollerNormalN: number;
  peakForceResidualN: number;
  peakMomentResidualNm: number;
  maxSaturation: number;
  capacity: GraspCapacityLimits;
  lastStep: WrenchFeasibility | null;
}
export interface VegetableTransfer {
  /** New crossings this tick and lifetime totals, in kg. Remaining counts everything still outside the pot. */
  enteredKg:number;spilledKg:number;receivedKg:number;spilledTotalKg:number;remainingKg:number;
  onTrayKg:number;airborneKg:number;complete:boolean;
  wrench?: VegetableWrenchAudit;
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
// The low shoulder on the P05 rig needs room for the knob to swing forward
// over the roller. Keep the incoming tray behind the bracket until it rises.
const shortCookStance={reachM:0.47, shoulderM:-0.12} as const;
export function vegetablePourStance(preset:StaffPreset){
  return preset==="p05"?shortCookStance:VEGETABLE_POUR_COOK_STANCE;
}
const maxPitch=1.21, maxPitchRate=1.35, gravity=9.80665;
// Assumptions for damp chopped vegetables sliding on the board and stainless lip.
const staticFriction=0.38,slidingFriction=0.27;
const steel=new MeshStandardMaterial({color:0xaab9bf,metalness:0.76,roughness:0.35});
const v=(p:RigidPose)=>new Vector3(p.p[0],p.p[2],-p.p[1]);
type CarrierContact = {world:SpatialContactWorld; carrier:string; holder:string; baseShape:number; wrench?:PourWrenchContext};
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
  private readonly rollerHalfLength=0.029;
  private rearSeat?:{holder:string;role:MealRole;pivot:Vector3;axis:Vector3;travel:number;pinchOffset:Vector3;leftPinchOffset?:Vector3};
  private bearingContacts:(()=>void)[]=[];
  private bearingOwner?:{holder:string;role:MealRole};
  private supported?:{holder:string;pivot:Vector3;localPivot:Vector3;rotation:Quaternion;arm:Vector3;leftArm?:Vector3;carryLeftArm?:Vector3;axis:Vector3;radial:Vector3;pinchOffset:Vector3};
  private twoHandActive=false;
  private leftAcquireStage:0|1=0;
  private carryLeftReleaseStage:0|1=0;
  private carryLeftReleaseTimer=0;
  private carryLeftReleaseTarget?:Vector3;
  private lastSlipped=false;
  private pendingMotionAudit?:{wrench:PourWrenchContext;check:WrenchFeasibility;refused:boolean;slipped:boolean};
  private lastKinematics?:{pose:RigidPose;linearVel:Vec3;angularVel:Vec3};
  private lastWrenchContext?:CarrierContact;
  private wrenchAudit?:VegetableWrenchAudit;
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
    this.twoHandActive=false;this.leftAcquireStage=0;this.carryLeftReleaseStage=0;this.carryLeftReleaseTimer=0;this.carryLeftReleaseTarget=undefined;this.lastSlipped=false;this.pendingMotionAudit=undefined;this.lastKinematics=undefined;this.lastWrenchContext=undefined;this.wrenchAudit=undefined;
    this.received=this.spilled=this.initialKg=0;this.startedEmpty=false;
    for(const p of this.pieces){p.position.copy(p.start);p.velocity.set(0,0,0);p.state="tray";p.speed=0;}
    this.render();
  }
  get complete(){return this.phase==="parked";}
  get stationed(){return this.complete||this.startedEmpty;}
  get onTray(){return this.startedEmpty?0:this.pieces.reduce((n,p)=>n+Number(p.state==="tray"),0);}
  /** Only dice still resting on the tray contribute to its mass, local first moment [kg·m], and origin inertia [kg·m²]. */
  carriedKg(beforePour:number,firstMoment?:Vector3,inertiaOrigin?:[number,number,number,number,number,number]){
    if(this.startedEmpty)return 0;
    if(!this.initialKg&&!firstMoment&&!inertiaOrigin)return beforePour;
    const batchKg=this.initialKg||beforePour;
    let retainedFraction=0,retainedCount=0;
    for(const p of this.pieces)if(p.state==="tray"){
      const m=p.fraction*batchKg;
      firstMoment?.addScaledVector(p.position,m);
      if(inertiaOrigin){
        const x=p.position.x,y=-p.position.z,z=p.position.y;
        inertiaOrigin[0]+=m*(y*y+z*z);inertiaOrigin[1]+=m*(x*x+z*z);inertiaOrigin[2]+=m*(x*x+y*y);
        inertiaOrigin[3]-=m*x*y;inertiaOrigin[4]-=m*x*z;inertiaOrigin[5]-=m*y*z;
      }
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
  private leftHandle(){
    return this.tray.getObjectByName("meal_grip_cook_left");
  }
  private carryLeftHandle(){
    return this.tray.getObjectByName("meal_grip_cook_carry_left");
  }
  private carryLeftOutboardOffset(){
    // Withdraw off the upper-left free-carry knob along the mirrored open mouth of the left hand pocket.
    return new Vector3(-0.44,0.23,-0.866).normalize().multiplyScalar(0.11).applyQuaternion(this.upright);
  }
  private currentAngle(){
    const s=this.supported;if(!s)return 0;
    const arm=this.handle(this.lastRole!).getWorldPosition(new Vector3()).sub(s.pivot);
    return Math.atan2(arm.y,arm.dot(s.radial))-Math.atan2(s.arm.y,s.arm.dot(s.radial));
  }
  private raised(angle:number){
    const s=this.supported!;
    return s.arm.clone().applyAxisAngle(s.axis,angle).add(s.pivot).add(s.pinchOffset);
  }
  private raisedLeft(angle:number){
    const s=this.supported!;
    if(!s.leftArm)return undefined;
    return s.leftArm.clone().applyAxisAngle(s.axis,angle).add(s.pivot);
  }
  private leftOutboardOffset(){
    // Approach along the exact open mouth of the left tool pinch at the lower rear-left knob
    // (-0.707, 0, -0.707), feeding the 17.5 mm sphere squarely between thumb_03_L and index_03_L.
    return new Vector3(-1,0,-1).normalize().multiplyScalar(0.065).applyQuaternion(this.upright);
  }
  /** Measure actual unilateral roller endpoint supports and rear pad supports at `pose`. */
  rackSupportsAt(
    contact: Pick<CarrierContact, "world" | "carrier" | "baseShape">,
    pose: RigidPose,
  ): { roller: WrenchSupportContact[]; rear: WrenchSupportContact[] } {
    return this.measureRackSupports({ ...contact, holder: "" }, pose);
  }
  /** Measure actual unilateral roller endpoint supports and rear pad supports at `pose`. */
  private measureRackSupports(contact:CarrierContact,pose:RigidPose):{roller:WrenchSupportContact[];rear:WrenchSupportContact[]}{
    const {world,carrier,baseShape}=contact;
    if(!world.hasAgent(carrier))return {roller:[],rear:[]};
    const base=world.agentSolids(carrier).find(s=>s.link==="body"&&s.shape===baseShape);
    if(!base)return {roller:[],rear:[]};
    const parts=world.fixtureSolids("vessel:soup-tipping-rest");
    const gapAt=(centre:Vector3)=>{
      const part=parts.find(({aabb:b})=>Math.hypot((b[0]!+b[3]!)/2-centre.x,
        (b[1]!+b[4]!)/2+centre.z,(b[2]!+b[5]!)/2-centre.y)<1e-5);
      if(!part)return;
      return solidGap(base.solid,pose,part.solid,null);
    };
    const roller:WrenchSupportContact[]=[];
    // Admit the 24-sided roller cylinder's chord ripple and 1.9 mm seating tolerance above world.skin;
    // solveGraspWrench enforces cap.maxRollerGapM (2.0 mm, matching restingSupport) as the physical gate.
    const supportWindow=Math.max(world.skin+0.0005,0.0020);
    const front=gapAt(this.fulcrum);
    if(front&&front.n[2]>0.4&&front.gap<=supportWindow&&front.gap>=-0.002){
      // Roller spans +/- rollerHalfLength along rack local Z (kitchen +/- Y when yaw=0).
      const span=new Vector3(0,0,this.rollerHalfLength).applyQuaternion(this.upright);
      const p1=this.fulcrum.clone().add(span),p2=this.fulcrum.clone().sub(span);
      // Contact surface sits at top of 9 mm radius roller along front.n into tray.
      const nIn:Vec3=[front.n[0],front.n[1],front.n[2]];
      const rOff=0.009;
      roller.push(
        {point:[p1.x+rOff*nIn[0],-p1.z+rOff*nIn[1],p1.y+rOff*nIn[2]],normalIntoTray:nIn,gapM:front.gap},
        {point:[p2.x+rOff*nIn[0],-p2.z+rOff*nIn[1],p2.y+rOff*nIn[2]],normalIntoTray:nIn,gapM:front.gap},
      );
    }
    const rear:WrenchSupportContact[]=[];
    for(const pad of this.rearPads){
      const c=pad.getWorldPosition(new Vector3()),g=gapAt(c);
      if(g&&g.n[2]>0.5&&g.gap<=supportWindow&&g.gap>=-0.002){
        const nIn:Vec3=[g.n[0],g.n[1],g.n[2]];
        rear.push({point:[c.x+0.009*nIn[0],-c.z+0.009*nIn[1],c.y+0.009*nIn[2]],normalIntoTray:nIn,gapM:g.gap});
      }
    }
    return {roller,rear};
  }
  private ensureAudit(wrench:PourWrenchContext):VegetableWrenchAudit{
    const cap:GraspCapacityLimits={...DEFAULT_P50_GRASP_CAPACITY,...wrench.capacity};
    if(!this.wrenchAudit){
      this.wrenchAudit={
        warmStart:Boolean(wrench.warmStart),
        mode:"unsupported",
        feasible:true,
        reason:"ok",
        evaluatedSteps:0,
        refusedSteps:0,
        slippedSteps:0,
        twoHandSteps:0,
        peakPinchRN:0,
        peakPinchLN:0,
        peakWristRNm:0,
        peakWristLNm:0,
        peakHandForceRN:0,
        peakHandForceLN:0,
        minRollerNormalN:Infinity,
        maxRollerNormalN:0,
        peakForceResidualN:0,
        peakMomentResidualNm:0,
        maxSaturation:0,
        capacity:cap,
        lastStep:null,
      };
    } else {
      this.wrenchAudit.capacity=cap;
      if(wrench.warmStart!==undefined)this.wrenchAudit.warmStart=wrench.warmStart;
    }
    return this.wrenchAudit;
  }
  private evaluateStepWrench(
    contact:CarrierContact,
    from:RigidPose,
    to:RigidPose,
    dt:number,
    includeRearPads:boolean,
    contactFrame:"from"|"to"="from",
  ):WrenchFeasibility|null{
    const w=contact.wrench;
    if(!w)return null;
    const poseAtContacts=contactFrame==="to"?to:from;
    const {roller,rear}=this.measureRackSupports(contact,poseAtContacts);
    const kin=rigidStepKinematics(from,to,w.dynamics.comLocalKitchen,dt,this.lastKinematics?.linearVel,this.lastKinematics?.angularVel,this.observedStep||dt);
    const inertiaWorld=rotateInertiaWorld(w.dynamics.inertiaLocal,poseAtContacts.q);
    return solveGraspWrench({
      dynamics:{
        massKg:w.dynamics.kg,
        comKitchen:contactFrame==="to"?kin.comTo:kin.comFrom,
        inertiaWorld,
        linearAccelKitchen:kin.linearAccel,
        angularVelKitchen:kin.angularVel,
        angularAccelKitchen:kin.angularAccel,
      },
      rollerSupports:roller,
      rearPadSupports:includeRearPads?rear:[],
      padContacts:w.padContacts,
      wrists:w.wrists,
      capacity:w.capacity,
    });
  }
  private recordAudit(wrench:PourWrenchContext,res:WrenchFeasibility,refused=false,slipped=false){
    const a=this.ensureAudit(wrench);
    a.evaluatedSteps++;
    a.mode=res.mode;
    a.feasible=res.feasible;
    a.reason=res.reason;
    a.lastStep=res;
    if(refused)a.refusedSteps++;
    if(slipped)a.slippedSteps++;
    if(res.mode==="two-hand"&&res.feasible)a.twoHandSteps++;
    if(res.feasible){
      a.peakPinchRN=Math.max(a.peakPinchRN,res.hands.R.summedPinchN);
      a.peakPinchLN=Math.max(a.peakPinchLN,res.hands.L.summedPinchN);
      a.peakWristRNm=Math.max(a.peakWristRNm,res.hands.R.wristTorqueMagNm);
      a.peakWristLNm=Math.max(a.peakWristLNm,res.hands.L.wristTorqueMagNm);
      a.peakHandForceRN=Math.max(a.peakHandForceRN,res.hands.R.resultantForceMagN);
      a.peakHandForceLN=Math.max(a.peakHandForceLN,res.hands.L.resultantForceMagN);
      for(const rn of res.rollerNormalN){
        a.minRollerNormalN=Math.min(a.minRollerNormalN,rn);
        a.maxRollerNormalN=Math.max(a.maxRollerNormalN,rn);
      }
      a.peakForceResidualN=Math.max(a.peakForceResidualN,res.forceResidualN);
      a.peakMomentResidualNm=Math.max(a.peakMomentResidualNm,res.momentResidualNm);
      a.maxSaturation=Math.max(a.maxSaturation,res.saturation.maxRatio);
    }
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
    this.bearingOwner=undefined;
    for(const release of this.bearingContacts)release();
    this.bearingContacts.length=0;
  }
  plan(role:MealRole,bilateralCarry=false){
    const grip=this.handle(role),stancePoint=grip.position.clone().sub(pivotLocal).applyQuaternion(this.upright).add(this.fulcrum);
    const carryLeft=role==="cook"&&bilateralCarry?this.carryLeftHandle():null;
    let target=stancePoint.clone(),key:string=this.phase;
    let leftTarget:Vector3|undefined;
    let leftPinch=false;
    // Correct the actual grip-to-fulcrum offset; a transported tray can arrive with a small yaw deviation.
    if(this.rearSeat){
      const s=this.rearSeat;
      target=grip.getWorldPosition(new Vector3()).sub(s.pivot).applyAxisAngle(s.axis,s.travel).add(s.pivot).add(s.pinchOffset);
      if(carryLeft){
        leftTarget=carryLeft.getWorldPosition(new Vector3()).sub(s.pivot).applyAxisAngle(s.axis,s.travel).add(s.pivot);
        if(s.leftPinchOffset)leftTarget.add(s.leftPinchOffset);
        leftPinch=true;
      }
      key="seat/rear-pad";
    }else if(this.phase==="approach"||this.phase==="seat"){
      const d=this.fulcrum.clone().sub(this.tray.localToWorld(pivotLocal.clone()));
      target=grip.getWorldPosition(new Vector3()).add(d);
      target.y+=this.phase==="approach"?0.075:-0.003;
      if(carryLeft){
        leftTarget=carryLeft.getWorldPosition(new Vector3()).add(d);
        leftTarget.y+=this.phase==="approach"?0.075:-0.003;
        leftPinch=true;
      }
    }else if(this.supported){
      const angle=this.currentAngle();
      if(this.phase==="release-carry-left"){
        target=this.raised(0);
        const carryPos=this.carryLeftHandle()?.getWorldPosition(new Vector3());
        if(this.carryLeftReleaseStage===0&&carryPos){
          // Stage 0: hold left wrist stationary while the glove opens flat off the upper knob.
          leftTarget=carryPos;
          leftPinch=true;
          key="release-carry-left/open";
        }else if(this.carryLeftReleaseTarget){
          // Stage 1: retract the flat open left hand outboard before approaching the rear pour knob.
          leftTarget=this.carryLeftReleaseTarget.clone();
          leftPinch=true;
          key="release-carry-left/retract";
        }
      }else if(this.phase==="acquire-left"){
        target=this.raised(0);
        const knob=this.raisedLeft(0);
        if(knob){
          leftTarget=this.leftAcquireStage===0?knob.clone().add(this.leftOutboardOffset()):knob;
          leftPinch=true;
        }
        key=`acquire-left/${this.leftAcquireStage}`;
      }else if(this.phase==="release-left"||this.phase==="parked"){
        // The rear pads arrest the tray slightly above zero pitch. Keep the
        // right pinch on the actual knob while the left hand withdraws.
        target=grip.getWorldPosition(new Vector3()).add(this.supported.pinchOffset);
        const knob=this.phase==="release-left"?this.raisedLeft(angle):undefined;
        if(knob){
          leftTarget=knob.clone().add(this.leftOutboardOffset());
          leftPinch=true;
        }
        key="release-left";
      }else{
        // Staff dispatch needs discrete FK targets. Keep each cook waypoint inside
        // the bearing's per-step angular travel so the hand stays seated on the grip.
        const increment=role==="cook"&&this.observedStep>0 ? Math.min(.105,.5*maxPitchRate*this.observedStep) : .105;
        const advance=Math.min(.026,increment*.25);
        const next=this.lastSlipped||this.phase==="lower"
          ?Math.max(0,Math.floor((angle-advance)/increment)*increment)
          :this.phase==="drain"?angle
            :Math.min(maxPitch,Math.ceil((angle+advance)/increment)*increment);
        target=this.raised(next);
        if(this.twoHandActive){
          leftTarget=this.raisedLeft(next);
          leftPinch=Boolean(leftTarget);
        }
        if(this.lastSlipped)key="slip/"+next.toFixed(3);
        else if(this.phase==="tilt"||this.phase==="lower")key+="/"+next.toFixed(3);
      }
    }
    return {phase:this.phase,key,target,leftTarget,leftPinch,stancePoint};
  }
  motion(grip:LinkMotion,role:MealRole,dt:number,holder:string,contact?:CarrierContact|null):LinkMotion|null{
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
    if(holder!==s.holder||role!==this.lastRole||dt<=0||this.phase==="parked"||this.phase==="release-carry-left"||this.phase==="acquire-left"||this.phase==="release-left"||pinch.distanceTo(from)>0.032){
      this.lastSlipped=false;
      this.pendingMotionAudit=undefined;
      return {from:accepted,to:accepted};
    }
    // When the hand reaches a waypoint before the loaded carrier, its observed absolute position
    // continues to supply torque while the rate-limited, swept carrier catches up.
    const arm=v(grip.to).sub(s.pinchOffset).sub(s.pivot),a=this.currentAngle();
    const proposed=Math.atan2(arm.y,arm.dot(s.radial))-Math.atan2(s.arm.y,s.arm.dot(s.radial));
    const next=Math.max(0,Math.min(maxPitch,Math.min(a+maxPitchRate*dt,Math.max(a-maxPitchRate*dt,proposed))));
    const poseForAngle=(ang:number)=>{
      const q=new Quaternion().setFromAxisAngle(s.axis,ang).multiply(s.rotation);
      const p=s.localPivot.clone().applyQuaternion(q).negate().add(s.pivot);
      return kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p,q,unit));
    };
    const nextPose=poseForAngle(next);
    const activeContact=contact??this.lastWrenchContext;
    this.lastSlipped=false;
    this.pendingMotionAudit=undefined;
    if(activeContact?.wrench){
      const lifted=a>0.005||next>0.005;
      const check=this.evaluateStepWrench(activeContact,accepted,nextPose,dt,!lifted,"from");
      if(check&&!check.feasible){
        // Refuse to retain a fictional hinge: never advance upward against gravity without
        // a force- and moment-feasible grasp; if already lifted and static hold also fails,
        // allow gravity-driven slip back toward the rear supporting pads.
        const holdCheck=a>0.005?this.evaluateStepWrench(activeContact,accepted,accepted,dt,false,"from"):null;
        if(a>0.005&&holdCheck&&!holdCheck.feasible){
          const slippedAngle=proposed<a-1e-4
            ?Math.max(0,Math.max(a-maxPitchRate*dt,proposed))
            :Math.max(0,a-Math.min(maxPitchRate,0.55)*dt);
          this.lastSlipped=true;
          this.pendingMotionAudit={wrench:activeContact.wrench,check,refused:true,slipped:true};
          return {from:accepted,to:poseForAngle(slippedAngle)};
        }
        this.pendingMotionAudit={wrench:activeContact.wrench,check,refused:true,slipped:false};
        return {from:accepted,to:accepted};
      }
    }
    return {from:accepted,to:nextPose};
  }
  /** Called once after the physical solver has applied the shared accepted hand/tray fraction. */
  observe(dt:number,availableKg:number,role:MealRole,acceptedPinch:Vector3,contact:CarrierContact|null):VegetableTransfer{
    if(!Number.isFinite(dt)||dt<0||dt>0.25||!Number.isFinite(availableKg)||availableKg<0)
      throw new RangeError("Invalid vegetable pour step");
    if(this.initialKg&&Math.abs(this.initialKg-availableKg)>1e-8)throw new Error("The initial vegetable load changed during transfer");
    const pendingAudit=this.pendingMotionAudit;
    this.pendingMotionAudit=undefined;
    if(dt>0)this.observedStep=dt;
    const before=this.received,loss=this.spilled;
    const grip=this.handle(role).getWorldPosition(new Vector3()),pivot=this.tray.localToWorld(pivotLocal.clone());
    const q=this.tray.getWorldQuaternion(new Quaternion()),held=grip.distanceTo(acceptedPinch)<0.032&&
      (!this.supported||this.supported.holder===contact?.holder);
    const xy=Math.hypot(pivot.x-this.fulcrum.x,pivot.z-this.fulcrum.z);
    const aligned=xy<0.010&&q.angleTo(this.upright)<0.15;
    const bearingOwner=this.rearSeat??this.bearingOwner;
    if(!this.supported&&(this.rearSeat||this.bearingContacts.length)&&
      (!held||!aligned||!contact||this.phase!=="seat"||
        (bearingOwner!==undefined&&(bearingOwner.holder!==contact.holder||role!==bearingOwner.role)))){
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
            this.bearingOwner={holder:contact.holder,role};
          }
          const carryLeftPos=this.carryLeftHandle()?.getWorldPosition(new Vector3());
          const leftPinchOffset=this.rearSeat?.leftPinchOffset??
            (contact.wrench?.leftPinchWorld&&carryLeftPos?contact.wrench.leftPinchWorld.clone().sub(carryLeftPos):undefined);
          this.rearSeat={holder:contact.holder,role,pivot:rear.pivot,axis,travel:Math.atan2(seat.front,Math.abs(lever)),
            pinchOffset:this.rearSeat?.pinchOffset??acceptedPinch.clone().sub(grip),leftPinchOffset};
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
          const leftObj=this.leftHandle();
          const leftArm=leftObj?leftObj.getWorldPosition(new Vector3()).sub(this.fulcrum):undefined;
          const carryLeftObj=this.carryLeftHandle();
          const carryLeftArm=carryLeftObj?carryLeftObj.getWorldPosition(new Vector3()).sub(this.fulcrum):undefined;
          // The bearing centre stays fixed, including the actual gap at the accepted pose.
          this.supported={holder:contact.holder,pivot:this.fulcrum.clone(),localPivot:this.tray.worldToLocal(this.fulcrum.clone()),
            rotation:q,arm,leftArm,carryLeftArm,radial,axis:radial.clone().cross(up).normalize(),pinchOffset:acceptedPinch.clone().sub(grip)};
          this.lastWrenchContext=contact;
          const nowPose=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
          this.lastKinematics={pose:nowPose,linearVel:[0,0,0],angularVel:[0,0,0]};
          // When a grasp wrench context is supplied for the cook:
          // - if the cook arrived holding the upper-left free-carry knob, the real 3-point rack now
          //   bears the tray; transfer left-hand support off the carry knob onto rear cook grip.
          // - otherwise test single-hand lift off the rear pads before advancing; if infeasible,
          //   engage the rear-left cook grip with the second hand while seated on the 3-point rack.
          if(contact.wrench&&role==="cook"){
            if(contact.wrench.carryLeftHeld&&carryLeftObj&&leftArm){
              this.carryLeftReleaseTarget=carryLeftObj.getWorldPosition(new Vector3()).add(this.carryLeftOutboardOffset());
              this.carryLeftReleaseStage=0;
              this.carryLeftReleaseTimer=0;
              this.twoHandActive=true;
              this.leftAcquireStage=0;
              this.phase="release-carry-left";
            }else{
              const probe=this.evaluateStepWrench(contact,nowPose,nowPose,dt,false);
              if(probe&&!probe.feasible&&leftArm){
                this.recordAudit(contact.wrench,probe,true,false);
                this.twoHandActive=true;
                this.leftAcquireStage=0;
                this.phase="acquire-left";
              }else{
                if(probe)this.recordAudit(contact.wrench,probe,false,false);
                this.twoHandActive=false;
                this.phase="tilt";
              }
            }
          }else{
            this.twoHandActive=false;
            this.phase="tilt";
          }
        }
      }
    }
    if(contact?.wrench)this.lastWrenchContext=contact;
    if(this.supported&&dt>0&&this.phase!=="parked"){
      const nowPose=kitchenLocalPoseFromThreeMatrix(this.tray.matrixWorld);
      if(this.phase==="release-carry-left"){
        const carryObj=this.carryLeftHandle();
        const carryPos=carryObj?carryObj.getWorldPosition(new Vector3()):undefined;
        const lp=contact?.wrench?.leftPinchWorld;
        if(this.carryLeftReleaseStage===0){
          this.carryLeftReleaseTimer+=dt;
          if(this.carryLeftReleaseTimer>=0.22||!carryPos||!lp){
            this.carryLeftReleaseStage=1;
          }
        }else{
          const clear=!carryPos||!lp||lp.distanceTo(carryPos)>0.065;
          if(clear){
            this.carryLeftReleaseStage=0;
            this.carryLeftReleaseTimer=0;
            this.carryLeftReleaseTarget=undefined;
            this.leftAcquireStage=0;
            this.phase="acquire-left";
          }
        }
      }else if(this.phase==="acquire-left"){
        const knob=this.raisedLeft(0);
        const lp=contact?.wrench?.leftPinchWorld;
        if(knob&&lp){
          const stageTarget=this.leftAcquireStage===0?knob.clone().add(this.leftOutboardOffset()):knob;
          if(this.leftAcquireStage===0&&lp.distanceTo(stageTarget)<0.008){
            this.leftAcquireStage=1;
          }
        }
        if(contact?.wrench){
          const check=this.evaluateStepWrench(contact,nowPose,nowPose,dt,false);
          if(check){
            const seatedLeft=this.leftAcquireStage===1&&Boolean(knob&&lp&&lp.distanceTo(knob)<0.0025);
            const hasLeftActive=check.hands.L.activeContacts>=2;
            const ready=check.feasible&&hasLeftActive&&seatedLeft;
            this.recordAudit(contact.wrench,check,false,false);
            if(ready){
              this.twoHandActive=true;
              this.phase="tilt";
            }
          }
        }
      }else if(this.phase==="release-left"){
        const knob=this.raisedLeft(0);
        const lp=contact?.wrench?.leftPinchWorld;
        const clear=!knob||!lp||lp.distanceTo(knob)>0.040;
        if(clear){
          this.twoHandActive=false;
          this.phase="parked";
          this.releaseGrip();
        }
      }else{
        this.inlet.update();
        const angle=this.currentAngle();
        if(pendingAudit){
          this.recordAudit(pendingAudit.wrench,pendingAudit.check,pendingAudit.refused,pendingAudit.slipped);
        }else if(contact?.wrench){
          const prior=this.lastKinematics?.pose??nowPose;
          const lifted=angle>0.005;
          const check=this.evaluateStepWrench(contact,prior,nowPose,dt,!lifted,"to");
          if(check)this.recordAudit(contact.wrench,check,!check.feasible,false);
        }
        if(contact?.wrench){
          const prior=this.lastKinematics?.pose??nowPose;
          const kin=rigidStepKinematics(prior,nowPose,contact.wrench.dynamics.comLocalKitchen,dt,this.lastKinematics?.linearVel,this.lastKinematics?.angularVel);
          this.lastKinematics={pose:nowPose,linearVel:kin.linearVel,angularVel:kin.angularVel};
        }
        const heldForDrain=this.phase==="drain";
        const steps=Math.ceil(dt*120);
        for(let i=0;i<steps;i++)this.advanceFood(dt/steps,held&&xy<0.015);
        if(this.phase==="tilt"&&(angle>=maxPitch-0.018||this.pieces.every(p=>p.state!=="tray")))this.phase="drain";
        if(heldForDrain&&this.pieces.every(p=>p.state==="pot"))this.phase="lower";
        if(this.phase==="lower"&&held&&angle<0.018&&this.supportedAtRest()){
          if(this.twoHandActive&&contact?.wrench?.leftPinchWorld){
            this.phase="release-left";
          }else{
            this.twoHandActive=false;
            this.phase="parked";
            this.releaseGrip();
          }
        }
      }
      this.render();
    }
    const onTrayKg=this.carriedKg(availableKg);
    return {enteredKg:this.received-before,spilledKg:this.spilled-loss,receivedKg:this.received,spilledTotalKg:this.spilled,
      remainingKg:Math.max(0,availableKg-this.received),onTrayKg,
      airborneKg:Math.max(0,availableKg-this.received-this.spilled-onTrayKg),complete:this.complete,
      ...(this.wrenchAudit?{wrench:{...this.wrenchAudit}}:{})};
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
