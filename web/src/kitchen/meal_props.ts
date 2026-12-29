import {Box3, BoxGeometry, CapsuleGeometry, CylinderGeometry, Group, InstancedMesh, LatheGeometry, Matrix4, Mesh,
  MeshStandardMaterial, Object3D, SphereGeometry, TorusGeometry, Vector2, Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import type {KitchenMealService, MealAssignment, MealDock, MealRole, MealStations, Station} from "./meal_service";
import {composePose,invertPose,kitchenLocalPoseFromThreeMatrix,solidGap,type LinkMotion,type RigidPose,type SolidShape} from "./spatial_contacts";
import {visibleSolids} from "./meal_contacts";
import type {StaffMotionProposal} from "./kitchen_staff";
import {bowlShellContacts,broccoliCargoMesh,broccoliPourPoint,broccoliServingBowl,broccoliScoopPoint,broccoliSpoonful,setBroccoliBowlPortions,setBroccoliIceFraction,setBroccoliPanPortions} from "./meal_side_props";
import {lemonBroccoliRecipe,servingShelf} from "./meal_side";
import {MealRinse,seatOnPrepDrainboard} from "./meal_rinse";
import {cupProfile, fitCookwareGrain, MealUtensil} from "./meal_utensils";
import {bowlAperture} from "./serving_ladle";
import {MealToolsWork} from "./meal_tools_work";
import {fitVegetableChute,VegetablePour} from "./meal_pour";
import {ProduceBilateralCarry} from "./produce_carry";
import {StoveStirring} from "./meal_stirring";
import {PastaStockPour} from "./meal_pasta_pour";
import {PastaDrain} from "./meal_pasta_drain";
import {PastaPotFiller} from "./meal_pot_filler";
import {SoupStockAdditions} from "./meal_soup_additions";
import {SoupPanTransfer} from "./meal_soup_transfer";
import {BroccoliFinish,fitSideCookBail} from "./meal_side_finish";
import {combiSeat} from "./meal_combi";
import {warmerPanSeat} from "./meal_warmer";
import {HotPanCarry} from "./meal_hot_carry";
import {produceMassProperties, shiftInertiaToCom, type SymInertia3} from "./produce_load";
import {familyBowlProfile} from "./family_bowl";
import stockpot20Manifest from "../../static/kitchen/meal/NSF-STOCKPOT-20QT.scene3d.v1.json";
import stockpot8Manifest from "../../static/kitchen/meal/NSF-STOCKPOT-8QT.scene3d.v1.json";

const stockpotManifests: Record<string, typeof stockpot20Manifest> = {
  "NSF-STOCKPOT-20QT": stockpot20Manifest,
  "NSF-STOCKPOT-8QT": stockpot8Manifest,
};

const material=(hex:number,metalness=0)=>new MeshStandardMaterial({color:hex,roughness:metalness ? 0.34 : 0.72,metalness});
const bowlSteel=material(0xb9c9d0,0.72), tomatoRed=material(0xa94124), green=material(0x588940);
const ivory=material(0xe9d5a8), yellow=material(0xe7be65), harvest=material(0xe67a27), celery=material(0x9abe68);
const brushKnobRadiusM=0.025, brushPinchOffsetM=0.053;
/** The cooler's shelf holds two vegetable trays one behind the other and rolls the rear one forward. They stand 15 cm
 * apart: with 18 mm between them Optimus could not draw the first one out. */
const trayPitchM=0.36,shelfRollMS=0.1;
const passAlongM={"soup-pan":-0.502,"pasta-pan":-0.150,"side-pan":0.257};
function part(parent: Object3D, geometry: Mesh["geometry"], mat: MeshStandardMaterial, x:number,y:number,z:number) {
  const mesh=new Mesh(geometry,mat); mesh.position.set(x,y,z); parent.add(mesh); return mesh;
}
function box(parent:Object3D, size:[number,number,number], mat:MeshStandardMaterial, x:number,y:number,z:number) {
  return part(parent,new BoxGeometry(...size),mat,x,y,z);
}
/** Only the exposed knob may meet the finger. Its centre can also lie inside the metal valve lever. */
function controlTouch(knob:Object3D,radiusM:number) {
  const anchor=new Object3D();anchor.name="control_touch";anchor.position.x=-0.65*radiusM;knob.add(anchor);
}
function tray(drain=false) {
  const group=new Group();
  const width=drain?0.176:0.30,length=drain?0.325:0.22;
  const endZ=length/2-0.004, endX=width/2-0.004;
  const floor=box(group,[width,0.012,length],bowlSteel,0,0.006,0);
  if(drain)floor.name="produce pan bottom";
  for(const side of [-1,1]) {
    if(drain&&side===-1){
      const endWidth=(width-0.062)/2;
      for(const end of [-1,1])box(group,[endWidth,0.050,0.008],bowlSteel,end*(0.031+endWidth/2),0.027,-endZ);
      box(group,[0.062,0.010,0.008],bowlSteel,0,0.047,-endZ);
      const outlet=new Object3D();outlet.name="produce drain";outlet.position.set(0,0.014,-length/2-0.001);group.add(outlet);
    }else box(group,[width,0.050,0.008],bowlSteel,0,0.027,side*endZ);
    box(group,[0.008,0.050,length],bowlSteel,side*endX,0.027,0);
  }
  return group;
}
function produce(chopped:boolean) {
  const out=tray(true);
  box(out,[0.159,0.015,0.307],ivory,0,0.0205,0).name="prep-board-insert";
  if(chopped) {
    const transform=new Matrix4();
    for(const [j,mat] of [harvest,green,celery,ivory].entries()) {
      const dice=new InstancedMesh(new BoxGeometry(0.018,0.017,0.019),mat,24);
      for(let i=0;i<24;i++) {
        const n=i*4+j;
        transform.makeRotationY(n*2.31).setPosition((n%5-2)*0.028,0.0365+Math.floor(n/50)*0.017,(Math.floor(n/5)%10-4.5)*0.028);
        dice.setMatrixAt(i,transform);
      }
      out.add(dice);
    }
    fitVegetableChute(out);
  } else {
    // Seat the unscaled ingredients on the insert using their actual lowest vertex.
    const seat=(item:Mesh)=>{item.position.y+=0.028-new Box3().setFromObject(item,true).min.y;};
    for(let i=0;i<4;i++){
      const carrot=part(out,new CylinderGeometry(0.014,0.003,0.134,10),harvest,-0.062+(i%2)*0.031,0.043,i<2?-0.0745:0.0745);
      carrot.rotation.x=Math.PI*0.47;seat(carrot);
      carrot.name=i===1?"carrot-on-board":"carrot-"+(i+1);carrot.userData.cutRow=true;
    }
    const zucchini=part(out,new CapsuleGeometry(0.024,0.085,4,14),green,0.018,0.045,-0.080);
    zucchini.name="zucchini";zucchini.rotation.x=Math.PI/2;seat(zucchini);
    const stalk=part(out,new CylinderGeometry(0.010,0.0115,0.125,12),celery,-0.006,0,0.071);
    stalk.name="celery";stalk.rotation.x=Math.PI/2;seat(stalk);
    for(let i=0;i<2;i++){
      const head=part(out,new SphereGeometry(0.033+i*0.003,14,10),i?celery:ivory,i?0.036:0.040,0.049,i?0.114:0.035);
      head.name=i?"cabbage":"onion";seat(head);
    }
    for(let i=0;i<4;i++) {
      const leaf=part(out,new SphereGeometry(0.027,8,6),green,0.052+(i%2)*0.017,0.059,i<2?-0.112:-0.047);
      leaf.name="spinach-"+(i+1);
      leaf.scale.set(0.64,0.25,1);leaf.rotation.z=Math.PI/2;seat(leaf);
    }
  }
  return out;
}

/** An opposed pinch closes on a physical 24 mm stainless handling bar. */
function handlingBar(root:Object3D,cookBarZ?:number,fittedFor?:"produce"|"beans"){
  const overhead=fittedFor==="produce";
  const bounds=new Box3().setFromObject(root),x=bounds.min.x-0.024,y=0.082;
  const gripX=overhead?0:x,gripY=overhead?0.132:y;
  const handle=part(root,new CylinderGeometry(0.012,0.012,0.092,14),bowlSteel,gripX,gripY,0);
  handle.rotation.x=Math.PI/2;
  for(const sign of [-1,1]){
    if(overhead){
      const foot=new Vector3(gripX+sign*0.035,0.038,cookBarZ!),corner=foot.clone(),top=new Vector3(gripX,gripY,0.042);
      corner.y=gripY;
      for(const [a,b] of [[foot,corner],[corner,top]] as const){
        const d=b.clone().sub(a),c=a.clone().lerp(b,0.5);
        const support=part(root,new CylinderGeometry(0.007,0.007,d.length(),12),bowlSteel,c.x,c.y,c.z);
        support.name="welded robot yoke";support.quaternion.setFromUnitVectors(new Vector3(0,1,0),d.normalize());
      }
    }else box(root,[0.032,0.020,0.015],bowlSteel,x+0.013,y,sign*0.041);
  }
  const anchor=new Object3D();anchor.name="meal_grip";anchor.position.copy(handle.position);root.add(anchor);
  if(overhead){const tip=new Object3D();tip.name="free grip end";tip.position.set(gripX,gripY,-0.046);root.add(tip);}
  if(cookBarZ===undefined)return;
  const lowWallX=x+0.028;
  if(!overhead)for(const z of [-0.041,0.041])box(root,[0.010,0.052,0.015],bowlSteel,lowWallX,0.060,z);
  // Mount the cook grip outside the GN rim, clear of the robot's axial approach.
  const highX=overhead?0.027:x+0.022,highY=0.154,sideZ=cookBarZ+(overhead?0.050:0);
  if(fittedFor) {
    // The 17.5 mm knob seats against both working pads across the three donor
    // hand sizes. Its two tubular supports weld it to the original steel lip.
    // The pantry tray's side bar already projects toward the approaching cook.
    // Put the free knob beyond that bar and the two original welded brackets.
    const pantry=fittedFor==="beans";
    const grip=pantry?new Vector3(x-.056,highY,.140):new Vector3(highX,highY,sideZ);
    const button=part(root,new SphereGeometry(.00875,24,16),bowlSteel,grip.x,grip.y,grip.z);
    button.name="cook bail";
    // Bring the stem in from the rim through the opening between the fingers
    // at pickup and while the cook rotates the loaded tray on its rack.
    const bend=new Vector3(grip.x+.022,grip.y+.0047,pantry?grip.z-.050:cookBarZ);
    const weld=grip.clone().addScaledVector(bend.clone().sub(grip).normalize(),.006);
    const foot=pantry?new Vector3(lowWallX,.037,.101):new Vector3(bend.x,.037,cookBarZ);
    for(const [a,b] of [[foot,bend],[bend,weld]] as const) {
      const axis=b.clone().sub(a), mid=a.clone().lerp(b,.5);
      const tube=part(root,new CylinderGeometry(.0038,.0038,axis.length(),16),bowlSteel,mid.x,mid.y,mid.z);
      tube.name="welded bail support";
      tube.quaternion.setFromUnitVectors(new Vector3(0,1,0),axis.normalize());
    }
    const cook=new Object3D();cook.name="meal_grip_cook";cook.position.copy(grip);root.add(cook);
    if(fittedFor==="produce"){
      // Lower rear-left 17.5 mm stainless knob for two-hand P50 tipping balance on the
      // 58 mm transverse roller. Placing it low and aft on the -Z rim keeps the gravity
      // moment across the R-L handle axis within P50 pinch/wrist limits through the full
      // pour arc while clearing the cooler back panel, sink/board/dish-return counters,
      // the tipping rest, and the robot's axial approach.
      const leftKnob=new Vector3(-0.079,0.020,-0.205);
      const leftButton=part(root,new SphereGeometry(.00875,24,16),bowlSteel,leftKnob.x,leftKnob.y,leftKnob.z);
      leftButton.name="rear cook grip";
      const bendOuter=new Vector3(leftKnob.x+0.030,0.045,-0.190);
      const leftWeld=leftKnob.clone().addScaledVector(bendOuter.clone().sub(leftKnob).normalize(),.006);
      const leftFoot=new Vector3(bendOuter.x,0.045,-0.1585);
      for(const [a,b] of [[leftFoot,bendOuter],[bendOuter,leftWeld]] as const){
        const axis=b.clone().sub(a),mid=a.clone().lerp(b,.5);
        const tube=part(root,new CylinderGeometry(.0038,.0038,axis.length(),16),bowlSteel,mid.x,mid.y,mid.z);
        tube.name="rear cook grip support";
        tube.quaternion.setFromUnitVectors(new Vector3(0,1,0),axis.normalize());
      }
      const leftAnchor=new Object3D();leftAnchor.name="meal_grip_cook_left";leftAnchor.position.copy(leftKnob);root.add(leftAnchor);
      // Mirrored upper-left 17.5 mm stainless knob near COM-X for unconstrained two-hand
      // free carry (board -> range and range -> dish return) with >= 25 mm tabletop clearance
      // across P05/P50/P95, aligned to the -0.205 m outboard plane of rear cook grip so cooler
      // shelf separation from side-lemons remains > 100 mm while keeping rear cook grip intact.
      // Offset the vertical stem to x = +0.055 m along the -Z rim so Optimus's axial pickup
      // approach corridor at (0, 0.132, -0.128) retains > 36 mm clearance (> 27 mm required)
      // while keeping the stem flush on the -Z lip for P05/P50/P95 bilateral carry & rack pours.
      const carryLeftKnob=new Vector3(0.005,highY,-0.205);
      const carryLeftButton=part(root,new SphereGeometry(.00875,24,16),bowlSteel,carryLeftKnob.x,carryLeftKnob.y,carryLeftKnob.z);
      carryLeftButton.name="carry cook grip left";
      const carryBend=new Vector3(carryLeftKnob.x+.050,carryLeftKnob.y+.0047,-cookBarZ);
      const carryWeld=carryLeftKnob.clone().addScaledVector(carryBend.clone().sub(carryLeftKnob).normalize(),.006);
      const carryFoot=new Vector3(carryBend.x,.037,-cookBarZ);
      for(const [a,b] of [[carryFoot,carryBend],[carryBend,carryWeld]] as const){
        const axis=b.clone().sub(a),mid=a.clone().lerp(b,.5);
        const tube=part(root,new CylinderGeometry(.0038,.0038,axis.length(),16),bowlSteel,mid.x,mid.y,mid.z);
        tube.name="carry cook grip support";
        tube.quaternion.setFromUnitVectors(new Vector3(0,1,0),axis.normalize());
      }
      const carryLeftAnchor=new Object3D();carryLeftAnchor.name="meal_grip_cook_carry_left";carryLeftAnchor.position.copy(carryLeftKnob);root.add(carryLeftAnchor);
    }
    return;
  }
  const bail=part(root,new CylinderGeometry(0.012,0.012,0.104,14),bowlSteel,highX,highY,sideZ);
  bail.rotation.z=Math.PI/2;bail.name="cook bail";
  for(const end of [-1,1]){
    const top=new Vector3(highX+end*0.044,highY,sideZ);
    const foot=new Vector3(end<0?lowWallX:top.x,0.037,0.104);
    const axis=top.clone().sub(foot),mid=foot.clone().lerp(top,0.5);
    const leg=part(root,new CylinderGeometry(0.007,0.007,axis.length(),12),bowlSteel,mid.x,mid.y,mid.z);
    leg.quaternion.setFromUnitVectors(new Vector3(0,1,0),axis.normalize());
    leg.name="welded bail support";
  }
  const cook=new Object3D();cook.name="meal_grip_cook";cook.position.copy(bail.position);root.add(cook);
}
type CargoId=keyof KitchenMealService["lots"];
function cargoHandle(obj:Object3D,role?:MealRole){
  return (role==="cook"?obj.getObjectByName("meal_grip_cook"):null)??obj.getObjectByName("meal_grip");
}
export interface PhysicalProp {
  id:string; mesh:Object3D; holder:string|null; variant?:string; motion?:LinkMotion; rinsePaddle?:MealRinse;
  separateLid?:Object3D; movableLid?:StockpotLid; fittedLid?:StockpotLid;
}
/** One removable donor part. Keep its accepted world pose when it leaves the fitted pot. */
export class StockpotLid {
  private readonly originalParent:Object3D;
  private readonly seat:Matrix4;
  private readonly initialVisibility:boolean;
  private local?:Matrix4;
  private frame?:Object3D|null;
  private world?:RigidPose;
  constructor(readonly mesh:Object3D){
    if(!mesh.parent)throw new Error("The catalog lid needs its original kettle mount");
    this.originalParent=mesh.parent;
    this.initialVisibility=mesh.visible;
    mesh.updateMatrix();
    this.seat=mesh.matrix.clone();
  }
  clearMotion(){this.local=undefined;this.frame=undefined;this.world=undefined;}
  reset(){
    if(this.mesh.parent!==this.originalParent)this.originalParent.add(this.mesh);
    this.seat.decompose(this.mesh.position,this.mesh.quaternion,this.mesh.scale);
    this.mesh.visible=this.initialVisibility;
    this.mesh.updateWorldMatrix(true,true);
    this.clearMotion();
  }
  fitted(){
    this.mesh.updateMatrix();
    return this.mesh.parent===this.originalParent&&this.mesh.matrix.elements.every((v,k)=>Math.abs(v-this.seat.elements[k]!)<1e-7)&&
      (!this.local||this.frame===this.mesh.parent&&this.local.equals(this.mesh.matrix));
  }
  motion(current:RigidPose):LinkMotion{
    // An unchanged local command on a parked lid cannot tow it along with its donor kettle.
    const from=this.world??current,parked=this.frame===this.mesh.parent&&this.local?.equals(this.mesh.matrix);
    return {from,to:parked?from:current};
  }
  accept(pose:RigidPose){
    this.world=pose;
    this.frame=this.mesh.parent;
    (this.local??=new Matrix4()).copy(this.mesh.matrix);
  }
  acceptFitted(pot:Object3D,pose:RigidPose){
    this.mesh.updateWorldMatrix(true,false);
    const relative=composePose(invertPose(kitchenLocalPoseFromThreeMatrix(pot.matrixWorld)),kitchenLocalPoseFromThreeMatrix(this.mesh.matrixWorld));
    this.accept(composePose(pose,relative));
  }
}
export interface FoodCutContact {bladeShapes:number[];foodShapes:number[];depthM:number}
function shapesAt(root:Object3D,point:Vector3){
  const p=root.worldToLocal(point.clone());
  const witness:SolidShape={kind:"sphere",c:[p.x,-p.z,p.y],r:0.0003};
  return visibleSolids(root).flatMap((shape,i)=>solidGap(shape,null,witness,null).gap<0.0002?[i]:[]);
}

export class MealProps {
  readonly root=new Group();
  readonly produceBaseShape:number;
  readonly cargo=new Map<CargoId,Object3D>();
  /** A shift scenario's multiple of the nominal pan and tray tares in `loadFor` (`shift_factors.ts`); 1 as written. */
  tareScale=1;
  private readonly carrySizes=new Map<CargoId,[number,number,number]>();
  readonly tools:MealToolsWork;
  readonly vegetablePour:VegetablePour;
  readonly produceCarry:ProduceBilateralCarry;
  readonly pastaPour:PastaStockPour;
  readonly pastaDrain:PastaDrain;
  readonly pastaFiller:PastaPotFiller;
  readonly broccoliFinish:BroccoliFinish;
  readonly soupAdditions:SoupStockAdditions;
  readonly soupTransfer:SoupPanTransfer;
  readonly hotPan:HotPanCarry;
  private readonly cutPair:FoodCutContact;
  private whole=produce(false); private diced=produce(true);
  private readonly produceMass:ReturnType<typeof produceMassProperties>;
  private family=new Group();
  private bowls:{soup:Group;side:Group;liquid:Mesh;pasta:InstancedMesh;kg:number}[]=[];
  private panFood=new Map<"soup"|"pasta",Mesh>();
  private readonly hotelInterior:{width:number;depth:number;height:number};
  private ladleSocket:Object3D;private ladleFood=new Map<string,Object3D>();private loadedFood?:Object3D;
  private soupSurface:Mesh; private pastaWater:Mesh;private pastaContents:Group;
  readonly rinse=new MealRinse();
  private readonly rinseObstructions:Object3D[];
  private fillerValve:Mesh;private boardHandle:Object3D;
  private fixed:PhysicalProp[]=[];
  private readonly kettleLids=new Map<string,StockpotLid>();
  private deposited=new Map<string,{at:Station;pose:RigidPose}>();
  private readonly spareTray=new Group();
  private readonly spoiledTray=new Group();
  private frontGapM=0;
  private held=new Map<string,RigidPose>();
  private static async vessel(id:string,load:(id:string)=>Promise<Object3D>){
    const asset=await load(id);
    const bounds=new Box3().setFromObject(asset),center=bounds.getCenter(new Vector3());
    asset.position.set(-center.x,-bounds.min.y,-center.z);
    const manifest=stockpotManifests[id];
    const fixture=manifest?.fixtures[0];
    if(fixture){
      const m=manifest.coordinate_contract.blender_to_gltf_matrix;
      for(const socket of fixture.sockets){
        if(socket.socket_id!=="grip_L"&&socket.socket_id!=="grip_R")continue;
        const [bx=0,by=0,bz=0]=socket.local_pos_m;
        const marker=new Object3D();
        marker.name="stockpot_manifest_"+socket.socket_id;
        marker.position.set(
          m[0]![0]!*bx+m[0]![1]!*by+m[0]![2]!*bz+m[0]![3]!,
          m[1]![0]!*bx+m[1]![1]!*by+m[1]![2]!*bz+m[1]![3]!,
          m[2]![0]!*bx+m[2]![1]!*by+m[2]![2]!*bz+m[2]![3]!,
        );
        asset.add(marker);
      }
    }
    const placed=new Group();placed.add(asset);return placed;
  }
  static async load(stations:MealStations,read?:(id:string)=>Promise<Object3D>) {
    const loader=new GLTFLoader();
    const load=read??(async id=>(await loader.loadAsync("/kitchen/meal/"+id+".glb")).scene);
    const [soup,pasta,pan,knife,ladle,stirring]=await Promise.all([this.vessel("NSF-STOCKPOT-20QT",load),
      this.vessel("NSF-STOCKPOT-8QT",load),this.vessel("NSF-HOTEL-PAN-HALF-4IN",load),MealUtensil.load("knife",load),
      MealUtensil.load("ladle",load),StoveStirring.load(stations,load)]);
    const props = new MealProps(stations,soup,pasta,pan,knife,ladle,stirring);
    // The deep ladle cuts and bends a fresh mesh from the original stainless shank during assembly.
    fitCookwareGrain(props.root);
    return props;
  }
  private constructor(private stations:MealStations,soupPot:Group,pastaPot:Group,pan:Group,readonly knife:MealUtensil,ladle:MealUtensil,readonly stirring:StoveStirring) {
    this.root.name="Family service cookware and ingredients";
    this.root.add(stirring.root);
    for(const [id,dock] of [["cooler",stations.cooler],["freezer",stations.freezer]] as const){
      const shelf=new Group();
      const halfSpan=id==="cooler"?0.425:0.35;
      const extension=id==="cooler"?0.060:0,back=id==="cooler"?0.18:0;
      box(shelf,[0.31+extension+back,0.018,2*halfSpan],bowlSteel,(back-extension)/2,-0.009,0);
      const shelfHeight=dock.work[2]-(id==="cooler"?0.050:0);
      for(const x of [-0.12-extension,0.12+back])for(const z of [-halfSpan+0.04,halfSpan-0.04])
        box(shelf,[0.022,shelfHeight,0.022],bowlSteel,x,-shelfHeight/2-0.018,z);
      this.place(shelf,dock,id==="cooler"?-0.09:0,id==="cooler"?-0.035:0.10);
      if(id==="cooler")shelf.position.y-=0.050;
      this.root.add(shelf);this.fixed.push({id:id+"-shelf",mesh:shelf,holder:null});
    }
    const veg=new Group();veg.add(this.whole,this.diced);this.diced.visible=false;
    this.cargo.set("produce",veg);
    for(const id of ["base","beans","dry-pasta"] as const)this.cargo.set(id,tray());
    const panSize=new Box3().setFromObject(pan,true).getSize(new Vector3()),servingPanHeightM=panSize.y;
    // FrankenSim's _build_hotel_pan sets the walls 14 mm inward, with 4 mm steel and a 3 mm base.
    this.hotelInterior={width:panSize.x-0.036,depth:panSize.z-0.036,height:panSize.y-0.007};
    const passPasta=pan.clone(true),passSoup=pan.clone(true);
    this.cargo.set("soup-pan",passSoup);this.cargo.set("pasta-pan",passPasta);
    for(const [id,n] of this.cargo) {
      // The chef holds the soup hotel by its two rolled flanges. The other
      // carriers use a welded bar for an opposed grip.
      if(id!=="soup-pan")handlingBar(n,id==="produce"?0.1585:id==="base"||id==="beans"||id==="dry-pasta"?0.095:undefined,
        id==="beans"||id==="produce"?id:undefined);
    }
    this.rinseObstructions=veg.children.filter(part=>part instanceof Mesh);
    const bottom=shapesAt(veg,this.whole.getObjectByName("produce pan bottom")!.getWorldPosition(new Vector3()));
    if(bottom.length!==1)throw new Error("Ambiguous steel produce pan bottom");
    this.produceBaseShape=bottom[0]!;
    this.produceMass=produceMassProperties(veg,this.whole,this.diced);
    const carrots=this.whole.children.filter((n):n is Mesh<CylinderGeometry>=>n instanceof Mesh&&n.userData.cutRow===true);
    this.cutPair={bladeShapes:shapesAt(knife.mesh,knife.socketWorld("blade_belly",new Vector3())),
      foodShapes:carrots.flatMap(c=>shapesAt(veg,c.getWorldPosition(new Vector3()))),
      depthM:2*Math.max(...carrots.map(c=>Math.max(c.geometry.parameters.radiusTop,c.geometry.parameters.radiusBottom)))};
    if(this.cutPair.bladeShapes.length!==1||new Set(this.cutPair.foodShapes).size!==4)throw new Error("Ambiguous knife/produce cutting solids");
    for(const [id,parcel] of [["soup",passSoup],["pasta",passPasta]] as const){
      const food=box(parcel,[this.hotelInterior.width-0.0005,0.001,this.hotelInterior.depth-0.0005],id==="soup"?tomatoRed:yellow,0,0.047,0);
      food.name=id+"-serving-surface";food.userData.liquid=true;this.panFood.set(id,food);
    }
    for(const id of ["broccoli-stock","side-lemons","side-dressing","side-pan"] as const)this.cargo.set(id,broccoliCargoMesh(id));
    fitSideCookBail(this.cargo.get("side-lemons")!,"caddy");
    this.broccoliFinish=new BroccoliFinish(this.cargo.get("broccoli-stock")!,this.cargo.get("side-dressing")!,stations.combi,this.cargo.get("side-pan")!);
    for(const id of ["produce","broccoli-stock","side-lemons","side-dressing","side-pan","pasta-pan","soup-pan"] as const){
      // Each vessel is still unposed here. Its handles, food and shell are assembled in local metres.
      const size=new Box3().setFromObject(this.cargo.get(id)!,true).getSize(new Vector3());
      this.carrySizes.set(id,[size.z,size.x,size.y]);
    }
    this.root.add(this.broccoliFinish.root);
    for(const [id,group] of this.cargo){group.name="Meal cargo "+id;this.root.add(group);}
    for(const [id,mesh] of [["produce-spare",this.spareTray],["produce-spoiled",this.spoiledTray]] as const){
      mesh.name=id;mesh.visible=false;
      for(const part of veg.children)if(part!==this.diced)mesh.add(part.clone(true));
      this.root.add(mesh);this.fixed.push({id,mesh,holder:null});
    }
    for(const [pot,dock] of [[soupPot,stations.soup],[pastaPot,stations.pasta]] as const){
      this.place(pot,dock,0,0);
      // Each stockpot's origin is its steel base. The general placement clearance would leave it above the grate.
      pot.position.y=dock.work[2];
      this.root.add(pot);
      const soup=dock===stations.soup,id=soup?"stockpot-soup":"stockpot-pasta";
      this.fixed.push({id,mesh:pot,holder:null});
      // Both published stockpots include a separate, removable lid.
      const lid=pot.getObjectByName("asset_nsf_stockpot_"+(soup?"20qt":"8qt")+"_lid");
      if(!lid)throw new Error("Missing removable lid on "+id);
      lid.visible=false;
      this.kettleLids.set(id,new StockpotLid(lid));
      pot.traverse(node=>{
        // FrankenSim's static catalog preview freezes a water disk and a foam disk at 72/77% of pot height.
        // Our measured batch provides those levels. Neither preview disk is steel an entering ladle can hit.
        if(node instanceof Mesh && ["liquid_water_clear","foam_bikerman_white"].includes(node.material.name)){
          node.visible=false;node.userData.liquid=true;
        }
      });
    }
    this.vegetablePour=new VegetablePour(veg,this.diced,soupPot,stations.soup.yaw);
    this.produceCarry=new ProduceBilateralCarry(veg);
    this.root.add(this.vegetablePour.rack,this.vegetablePour.piecesInWorld);
    this.fixed.push({id:"soup-tipping-rest",mesh:this.vegetablePour.rack,holder:null});
    this.soupAdditions=new SoupStockAdditions(this.cargo.get("base")!,this.cargo.get("beans")!,soupPot,stations.soup);
    this.root.add(this.soupAdditions.root);
    this.seat(passSoup,"soup-pan","soup");this.root.updateMatrixWorld(true);
    this.hotPan=new HotPanCarry(passSoup,"range");
    this.soupTransfer=new SoupPanTransfer(soupPot,passSoup,stirring.soupLadle(),stations.soup);
    this.soupTransfer.bindRimHardware({produce:veg,produceLoad:()=>this.produceLoad(0,true),vegetableRack:this.vegetablePour.rack,
      ingredientRack:this.soupAdditions.physical().find(p=>p.id==="soup-addition-tipping-rest")!.mesh});
    this.root.add(this.soupTransfer.root);
    this.pastaPour=new PastaStockPour(this.cargo.get("dry-pasta")!,pastaPot,stations.pasta.yaw);
    this.root.add(this.pastaPour.root);
    this.fixed.push({id:"pasta-carton-rest",mesh:this.pastaPour.rest,holder:null});
    this.seat(passPasta,"pasta-pan","pasta");this.root.updateMatrixWorld(true);
    this.pastaDrain=new PastaDrain(this.pastaPour,pastaPot,passPasta,stations.pasta.yaw);
    this.root.add(this.pastaDrain.root);
    this.soupSurface=part(soupPot,new CylinderGeometry(0.147,0.146,0.003,28),tomatoRed,0,0.015,0);
    this.soupSurface.userData.liquid=true;
    const water=new MeshStandardMaterial({color:0x82adb8,roughness:0.15,transparent:true,opacity:0.53,depthWrite:false});
    this.pastaWater=part(pastaPot,new CylinderGeometry(0.113,0.112,0.003,28),water,0,0.015,0);
    this.pastaWater.name="measured pasta water";this.pastaWater.userData.liquid=true;
    this.pastaContents=new Group();
    const elbows=new InstancedMesh(new TorusGeometry(0.009,0.0038,6,8,Math.PI*1.24),yellow,45),matrix=new Matrix4();
    for(let i=0;i<45;i++){
      const r=0.078*Math.sqrt((i+0.5)/45),angle=i*2.39996;
      matrix.makeRotationX(Math.PI/2).multiply(new Matrix4().makeRotationZ(angle)).setPosition(Math.cos(angle)*r,0.062,Math.sin(angle)*r);
      elbows.setMatrixAt(i,matrix);
    }
    this.pastaContents.add(elbows);pastaPot.add(this.pastaContents);
    this.ladleSocket=ladle.mesh.getObjectByName("pour_target")!;
    for(const count of [4,5] as const){
      const greens=broccoliSpoonful(count);greens.position.y=-0.032;this.ladleFood.set("broccoli-"+count,greens);
    }
    for(const [name,food] of this.ladleFood){food.name="spoonful-"+name;food.userData.liquid=true;}
    const filler=new Group(),steel=bowlSteel;
    filler.name="pasta-filler";
    // A wall-mounted commercial pot filler reaches over the front burner.
    part(filler,new CylinderGeometry(0.013,0.013,0.57,12),steel,0.45,0.28,0.04);
    box(filler,[0.49,0.025,0.025],steel,0.215,0.55,0.04);
    const nozzle=part(filler,new CylinderGeometry(0.015,0.015,0.10,12),steel,-0.02,0.50,0.04);
    nozzle.name="pasta filler outlet";
    box(filler,[0.26,0.018,0.025],steel,-0.135,0.50,0.04);
    this.fillerValve=part(filler,new SphereGeometry(0.022,10,8),material(0x336b8c),-0.26,0.50,0.04);
    controlTouch(this.fillerValve,0.022);
    const waterStream=part(filler,new CylinderGeometry(0.0045,0.0045,1,8),material(0x8ac6db),0,0,0);
    waterStream.name="pasta water jet";waterStream.userData.liquid=true;waterStream.visible=false;
    this.place(filler,stations.pasta,0,0);this.root.add(filler);this.fixed.push({id:"pasta-filler",mesh:filler,holder:null});
    this.pastaFiller=new PastaPotFiller(pastaPot,nozzle,this.fillerValve,waterStream);
    for(const node of [this.rinse.equipment,this.rinse.channels,this.rinse.spray]){
      this.place(node,stations.sink,0,0);node.position.y=stations.sink.work[2];this.root.add(node);
    }
    controlTouch(this.rinse.lever,0.019);
    this.fixed.push({id:"rinse-supply",mesh:this.rinse.plumbing,holder:null},{id:"rinse-sprayer",mesh:this.rinse.trigger,holder:null,rinsePaddle:this.rinse});
    const boardBrush=new Group(),bristles=material(0xe5d7be);
    boardBrush.name="board-brush";
    // A removable drip saucer stands on the steel to the right of the HDPE board and the catalog knife.
    // Two rails support the brush clear of the drippings and leave its knob exposed to the cook.
    box(boardBrush,[0.108,0.004,0.083],bowlSteel,0,0.002,0).name="brush drainer";
    for(const z of [-0.023,0.023])box(boardBrush,[0.098,0.008,0.005],bowlSteel,0,0.008,z);
    box(boardBrush,[0.092,0.024,0.060],bristles,0,0.024,0);
    part(boardBrush,new CylinderGeometry(0.014,0.018,0.090,10),material(0x9ca584),0,0.075,0);
    this.boardHandle=part(boardBrush,new SphereGeometry(brushKnobRadiusM,12,10),material(0x8a9a86),0,0.127,0);
    controlTouch(this.boardHandle,brushKnobRadiusM);
    this.place(boardBrush,stations.board,0.70,-0.18);
    boardBrush.position.y=stations.board.work[2]-0.019; // The catalog board is 19 mm thick on this tabletop.
    this.root.add(boardBrush);this.fixed.push({id:"board-brush",mesh:boardBrush,holder:null});
    // The OEM flush-mounted aluminum shelf replaces part of the source prep tabletop. Its top shares the
    // existing fixture's measured support plane. The thermostat and pilot light sit on the aisle-side apron.
    const heater=new Group(),height=servingShelf.heightM;
    heater.name=servingShelf.model;
    const graphite=material(0x43494c,0.65),aluminum=material(0x849194,0.72);
    box(heater,[servingShelf.depthM,height,servingShelf.widthM],bowlSteel,0,-height/2,0);
    box(heater,[servingShelf.depthM-0.018,0.001,servingShelf.widthM-0.018],aluminum,0,0.0005,0);
    box(heater,[0.012,0.048,0.110],graphite,-0.254,-0.045,0.42);
    const dial=part(heater,new CylinderGeometry(0.015,0.015,0.013,14),graphite,-0.266,-0.045,0.44);dial.rotation.z=Math.PI/2;
    part(heater,new SphereGeometry(0.005,8,6),material(0xcb8233),-0.261,-0.045,0.393);
    this.place(heater,stations.pass,-0.024,-0.106);heater.position.y=stations.pass.work[2];
    // The surveyed static prep table already provides the flush top's collision surface at this height.
    this.root.add(heater);
    // The same porcelain profile whose mass and surfaces family_bowl.ts uses for each landed portion's heat.
    const ceramic=new LatheGeometry(familyBowlProfile.map(([r,h])=>new Vector2(r,h)),32);
    const [foot]=familyBowlProfile[1]!,[lipR,lipH]=familyBowlProfile[5]!;
    for(let i=0;i<5;i++){
      const dish=new Group();
      part(dish,ceramic,ivory,0,0,0);
      dish.userData.contactShapes=bowlShellContacts(foot,lipR,lipH);
      const liquid=part(dish,new CylinderGeometry(1,1,0.003,28),tomatoRed,0,0.009,0);
      liquid.name="soup-in-bowl";liquid.userData.liquid=true;
      const servedPasta=new InstancedMesh(elbows.geometry,yellow,25);
      servedPasta.name="pasta-in-bowl";servedPasta.userData.liquid=true;servedPasta.count=0;
      dish.add(servedPasta);
      // Keep a palm-width clear behind the hot GN's rear flange. A cook can
      // grasp it with both hands without entering the first family's ceramic.
      this.place(dish,stations.pass,(i-2)*0.208-0.024,0.116);
      dish.position.y=stations.pass.work[2]+0.001;
      this.family.add(dish);
      this.fixed.push({id:"service-bowl-"+(i+1),mesh:dish,holder:null});
      // Use the clear back strip at the far end of the same 96-inch counter for the greens.
      // This leaves room to lower the cook's elbow outside the adjacent four-inch hotel pans.
      const side=broccoliServingBowl(0);this.place(side,stations.pass,(i-2)*0.208-1.213,0.273);
      side.position.y=stations.pass.work[2];
      this.family.add(side);this.fixed.push({id:"broccoli-bowl-"+(i+1),mesh:side,holder:null});
      this.bowls.push({soup:dish,side,liquid,pasta:servedPasta,kg:-1});
    }
    this.root.add(this.family);
    const familyRim=bowlAperture(this.bowls[0]!.soup);
    const elbow=this.pastaDrain.cookedElbows.geometry.parameters;
    // The faceted rim's inradius must contain the ladle mouth plus the outer radius of a noodle at its edge.
    const bowlInradius=familyRim.radius*Math.cos(Math.PI/familyRim.segments);
    const pastaSpread=Math.max(0,bowlInradius-cupProfile[cupProfile.length-1]![0]-(elbow.radius+elbow.tube));
    // The board occupies x 4.400–5.010 m. The remaining 238 mm of bare steel
    // on its left supports the whole stand and keeps the family receivers free.
    const rackPoint=new Object3D();this.place(rackPoint,stations.pass,-1.620,-0.025);
    rackPoint.position.y=stations.pass.work[2];const ladleSeat=ladle.rack(rackPoint.position,stations.pass.yaw);
    // The transfer arm approaches the board from the aisle with a 0.30 m tray.
    // Keep the knife on the exposed steel at the left end, outside that swept load.
    this.place(rackPoint,stations.board,-0.433,-0.075);
    rackPoint.position.y=boardBrush.position.y;const knifeSeat=knife.rack(rackPoint.position,stations.board.yaw);
    this.root.add(knifeSeat.rack,ladleSeat.rack);
    this.fixed.push({id:"prep-knife-rest",mesh:knifeSeat.rack,holder:null},{id:"service-ladle-rest",mesh:ladleSeat.rack,holder:null});
    this.root.add(knife.mesh,ladle.mesh);
    this.tools=new MealToolsWork({"prep-knife":{tool:knife,park:knifeSeat.pose},
      "service-ladle":{tool:ladle,park:ladleSeat.pose}},{
      boardY:()=>this.whole.getObjectByName("prep-board-insert")!.localToWorld(new Vector3(0,0.0075,0)).y,
      soupServing:()=>({source:passSoup,bowls:this.bowls.map(bowl=>bowl.soup),
        support:this.root.parent?.getObjectByName("fx_"+this.stations.pass.fixture.replaceAll("-","_")),
        obstructions:[passPasta,this.cargo.get("side-pan")!,ladleSeat.rack,ladle.mesh]}),
      cookedElbows:this.pastaDrain.cookedElbows,
      pastaServing:()=>{
        const counter=this.root.parent?.getObjectByName("fx_"+this.stations.pass.fixture.replaceAll("-","_"));
        return {source:passPasta,bowls:this.bowls.map(b=>b.soup),
          obstructions:[passSoup,passPasta,this.cargo.get("side-pan")!,ladleSeat.rack,...(counter?[counter]:[])]};
      },
      panInterior:c=>{
        const veg=c==="broccoli",pan=this.cargo.get(veg?"side-pan":c==="soup"?"soup-pan":"pasta-pan")!;
        return {floor:pan.localToWorld(new Vector3(0,veg?0.004:0.003,0)).y,
          rim:pan.localToWorld(new Vector3(0,veg?lemonBroccoliRecipe.panSizeM[2]:servingPanHeightM,0)).y,
          surface:veg?broccoliScoopPoint(pan).y:this.panFood.get(c)!.localToWorld(new Vector3(0,0.002,0)).y};
      },
      stancePoint:(job,c,ordinal,phase)=>{
        if(job==="knife")return knifeSeat.rack.getWorldPosition(new Vector3()).lerp(
          this.whole.getObjectByName("carrot-on-board")!.getWorldPosition(new Vector3()),0.55);
        if(phase==="rack")return ladleSeat.rack.getWorldPosition(new Vector3());
        const dish=this.bowls[Math.min(4,Math.floor(ordinal/5))]!;
        const source=this.cargo.get(c==="broccoli"?"side-pan":c==="soup"?"soup-pan":"pasta-pan")!.getWorldPosition(new Vector3());
        const dest=(c==="broccoli"?dish.side:dish.soup).getWorldPosition(new Vector3());
        // A cook can reach adjacent pans and bowls from the same position. Only step down the counter
        // when their lateral separation exceeds a comfortable two-sided arm sweep.
        const tangent=new Vector3(Math.sin(stations.pass.yaw),0,Math.cos(stations.pass.yaw));
        const distance=Math.abs(dest.clone().sub(source).dot(tangent));
        // The broccoli bowls occupy the back row. Step squarely in front of them; that long
        // forward reach leaves less lateral travel for the loaded wrist than the near row.
        const stance=distance<=0.15?source.lerp(dest,0.5):phase==="scoop"?source:dest;
        // A right-handed cook stands with the working shoulder in front of
        // this particular bowl or pan. Reaching across both pans from their
        // midpoint can push the outside of the palm through the other flange.
        return stance.addScaledVector(tangent,phase==="pour"?-0.12:-0.10);
      },
      foodPoint:(job,c,ordinal,receiving,releasedFraction=0)=>{
        // Present the near side of the thicker carrot section to the actual belly of the blade.
        if(job==="knife")return this.whole.getObjectByName("carrot-on-board")!.localToWorld(new Vector3(-0.011,0.022,0));
        if(receiving){
          const bowl=this.bowls[Math.min(4,Math.floor(ordinal/5))]!;
          if(c==="broccoli")return broccoliPourPoint(bowl.side);
          const target=c==="pasta"?this.tools.pasta.servingOffset(ordinal,pastaSpread,releasedFraction):new Vector3();
          const point=bowl.soup.localToWorld(target.setY(0.148));
          // The chef reaches across the pans to the rear row. Keep the rolled
          // handle and the underside of the P50 hand above their real flanges.
          const steel=this.cargo.get(c==="soup"?"soup-pan":"pasta-pan")!;
          point.y=Math.max(point.y,steel.localToWorld(new Vector3(0,servingPanHeightM,0)).y+0.12);
          return point;
        }
        if(c==="broccoli")return broccoliScoopPoint(this.cargo.get("side-pan")!);
        return this.panFood.get(c)!.localToWorld(new Vector3(0,0.029,0));
      },
    });
    this.root.add(this.tools.soup.root,this.tools.pasta.root);
  }
  /** The vegetables a robot fell with drop where it went down, and the next tray takes their place in the recipe. `supportM`
   * gives the height of what stands under a point (x, y, z of the floor plan). */
  spoilProduce(supportM:(x:number,y:number,z:number)=>number){
    const tray=this.cargo.get("produce")!,lost=this.spoiledTray;
    lost.position.copy(tray.position);lost.quaternion.copy(tray.quaternion);lost.updateMatrixWorld(true);
    // The hand that held it may have stayed up. Nobody holds it now: it falls flat on what is below its middle.
    const at=new Box3().setFromObject(lost).getCenter(new Vector3());
    const side=new Vector3(1,0,0).applyQuaternion(tray.quaternion),end=new Vector3(0,0,1).applyQuaternion(tray.quaternion);
    lost.rotation.set(0,Math.hypot(side.x,side.z)>.5?Math.atan2(-side.z,side.x):Math.atan2(end.x,end.z),0);
    lost.position.set(at.x,supportM(at.x,-at.z,at.y)+.004,at.z);
    lost.visible=true;lost.updateMatrixWorld(true);
    this.held.delete("produce");this.deposited.delete("produce");
  }
  /** How far the rear tray still has to roll to the front of the cooler's shelf. It starts once the first is out of the room. */
  private shelfGapM(batch:KitchenMealService){
    const gone=batch.history.find(j=>j.id==="produce")?.atS??batch.takeovers.find(t=>t.lost==="produce")?.atS;
    return gone===undefined?trayPitchM:Math.max(0,trayPitchM-shelfRollMS*(batch.elapsedS-gone));
  }
  private place(node:Object3D,dock:MealDock,along:number,across:number){
    const [x,y,z]=dock.work;
    const c=Math.cos(dock.yaw),s=Math.sin(dock.yaw);
    node.position.set(x+along*s+across*c,z+0.004,-y+along*c-across*s);
    node.rotation.set(0,dock.yaw,0);
  }
  reset(){
    this.spoiledTray.visible=false;this.frontGapM=0;
    this.deposited.clear();this.held.clear();this.tools.reset();this.vegetablePour.reset();this.produceCarry.reset();this.pastaPour.reset();this.pastaDrain.reset();this.pastaFiller.reset();this.rinse.reset();this.soupAdditions.reset();this.stirring.reset();this.soupTransfer.reset();this.broccoliFinish.reset();
    for(const lid of this.kettleLids.values())lid.reset();
  }
  /** Accepted pan transforms are also the transforms drawn in both the main view and the optical stream. */
  accept(id:string,pose:RigidPose) {
    if(this.tools.accept(id,pose)){
      if(id==="soup-pan")this.held.set(id,pose);
      return;
    }
    const part=this.kettleLids.get(id),free=part?.mesh.visible&&!part.fitted()?part.mesh:undefined;
    // The donor parents the lid to the pot. A parked lid stays in the room when
    // the cook applies the admitted pot pose later in this same tick.
    if(free)free.updateWorldMatrix(true,false);
    const parked=free?.matrixWorld.clone();
    if(this.soupTransfer.accept(id,pose)){
      if(free&&parked){
        free.parent!.updateWorldMatrix(true,false);
        parked.premultiply(free.parent!.matrixWorld.clone().invert()).decompose(free.position,free.quaternion,free.scale);
        free.updateWorldMatrix(false,true);
      }
      return;
    }
    if(this.stirring.accept(id,pose)||this.pastaPour.accept(id,pose)||this.pastaDrain.accept(id,pose)||this.soupAdditions.accept(id,pose)||this.broccoliFinish.accept(id,pose))return;
    this.held.set(id,pose);
    const obj=this.cargo.get(id as CargoId);
    if(obj)this.applyPose(obj,pose);
  }
  advanceSoupCarry(batch:KitchenMealService,worker:string,dt:number) {
    // Only the solver's accepted vessel attitude reaches this measurement.
    const kg=this.tools.soup.carriedPanDischargeKg(batch.soupHotel.contentsKg,dt);
    if(kg>0)batch.spillCarriedSoup(worker,kg);
  }
  private applyPose(obj:Object3D,pose:RigidPose) {
    obj.position.set(pose.p[0],pose.p[2],-pose.p[1]);
    obj.quaternion.set(pose.q[0],pose.q[2],-pose.q[1],pose.q[3]);
    obj.updateMatrixWorld(true);
  }
  private seat(node:Object3D,id:CargoId,at:Station,carrier?:MealRole){
    if(at==="dish-return"){
      // The 762 mm deep table leaves the wash crew a free receiving edge beside the conveyor.
      this.place(node,this.stations[at],0,-0.21);
      node.position.y=this.stations[at].work[2];return;
    }
    if(at==="board"&&id==="produce"){
      // The 176 mm bin sits fully on the 457 mm board, 20 mm inside its front edge.
      this.place(node,this.stations.board,0,-(0.457-0.176)/2+0.020);
      return;
    }
    if(at==="sink"){
      // All seven jets reach the tray from -14 to -1 mm along the counter. Keep the robot's
      // target centred. The cook grips the side bail and needs 4.5 mm more knuckle clearance
      // from the paddle during the descent. Both targets stay inside the spray.
      const along=carrier==="cook"?-0.012:-0.0075;
      this.place(node,this.stations.sink,id==="produce"?along:0,id==="produce"?-0.035:0);
      seatOnPrepDrainboard(node);return;
    }
    if(at==="combi"){combiSeat(node,this.stations.combi,id==="side-dressing");return;}
    if(at==="warmer"&&id==="side-pan"){warmerPanSeat(node,this.stations.warmer);return;}
    const side=id==="soup-pan" ? -0.31 : id==="pasta-pan" ? 0.30 : id==="beans" ? 0.30 : id==="base" ? -0.30 : id==="side-lemons"?0.22:0;
    const cold=at==="cooler"||at==="freezer";
    if(at==="cooler"){
      // Leave a hand's width alongside the GN's rear grip for the whole pull through the door.
      this.place(node,this.stations.cooler,id==="side-lemons"?-0.440:0,id==="produce"?this.frontGapM-0.174:0);
      node.position.y-=0.050;return;
    }
    if(at==="soup"||at==="pasta"){
      if(at==="soup"&&id==="soup-pan"){
        // The entire half hotel rests on the neighbouring idle 48-inch griddle plate. Its surveyed
        // top is 79.6 mm below this range's work height. Both ingredient trays stay on their burners.
        // The whole GN footprint fits on the griddle with room for both wrists past the pot filler.
        this.place(node,this.stations.soup,1.013,0.090);node.position.y=this.stations.soup.work[2]-0.0796;return;
      }
      // The two ranges face +kitchen X. Negative "along" is the positive-Y end of the stovetop.
      // The dry carton goes on the outer end of the pasta range. Leave 7 mm between the
      // entire 220-mm tray and the end of the 914-mm range, clear of the neighbouring bean delivery.
      const along=id==="dry-pasta"?-0.34:id==="beans"?-0.37:0.37;
      this.place(node,this.stations[at],along,-0.055);
      // The pasta hotel's base is at its origin. The range's pan_seat socket is on the actual steel.
      if(at==="pasta"&&id==="pasta-pan")node.position.y=this.stations.pasta.work[2];
      return;
    }
    if(at==="pass"&&(id==="soup-pan"||id==="pasta-pan"||id==="side-pan")){
      // Leave space between the rolled edges of the full broccoli GN and the half pasta hotel.
      this.place(node,this.stations[at],passAlongM[id],-0.207);
      // Present the long broccoli insert with its raised lifting bail away from the ladle working edge.
      if(id==="side-pan")node.rotateY(Math.PI);
      return;
    }
    this.place(node,this.stations[at],at==="pantry"||at==="pass"||cold ? side : 0,
      at==="pantry"?-0.21:0);
  }
  update(batch:KitchenMealService) {
    if(batch.menu==="soup-and-broccoli"&&batch.startAt!=="pass")setBroccoliIceFraction(this.cargo.get("broccoli-stock")!,batch.side.iceFraction);
    if(batch.startAt==="pass"){this.vegetablePour.stockEmpty();this.pastaPour.stockEmpty();this.pastaDrain.stockEmpty();this.soupAdditions.stockEmpty();}
    if(batch.completed.has("drain")){
      this.pastaPour.drain();
      this.pastaDrain.portion(batch.pastaAtPass?batch.pasta.contentsKg/batch.initialPastaAtPassKg:1-batch.portionsServed("pasta")/25);
    }
    this.whole.visible=!batch.completed.has("knife");this.diced.visible=!this.whole.visible;
    const gap=this.shelfGapM(batch);
    this.spareTray.visible=batch.spareProduceTrays>0;
    this.place(this.spareTray,this.stations.cooler,0,gap-0.174);this.spareTray.position.y-=0.050;
    this.frontGapM=batch.takeovers.some(t=>t.lost==="produce")?gap:0;
    const load=this.tools.portion(),inSpoon=load?.component,remaining=25-batch.portionsServed("broccoli");
    setBroccoliPanPortions(this.cargo.get("side-pan")!,remaining-(inSpoon==="broccoli"?1:0));
    const greens=Math.round(105*remaining/25)-Math.round(105*(remaining-1)/25);
    const held=load?this.ladleFood.get(inSpoon==="broccoli"?"broccoli-"+greens:load.component):undefined;
    if(held!==this.loadedFood){
      this.loadedFood?.removeFromParent();if(held)this.ladleSocket.add(held);this.loadedFood=held;
    }
    for(const [i,bowl] of this.bowls.entries()){
      bowl.side.visible=batch.menu==="soup-and-broccoli";
      const veg=batch.side.dishes[i]?.portions??0;
      setBroccoliBowlPortions(bowl.side,veg);
      const sideProp=this.fixed.find(p=>p.mesh===bowl.side);
      if(sideProp)sideProp.variant=String(veg);
      const dish=batch.dishes[i],kg=(dish?.soupKg??0)+(dish?.pastaKg??0);
      const physicalPasta=batch.pastaAtPass?.settledKgByBowl[i]??0;
      const planningKg=Math.max(0,(dish?.pastaKg??0)-physicalPasta);
      const pastaServed=batch.pastaAtPass?Math.round(planningKg*25/batch.initialPastaAtPassKg):
        Math.max(0,Math.min(5,batch.portionsServed("pasta")-i*5));
      if(bowl.kg===kg)continue;
      bowl.kg=kg;bowl.liquid.visible=Boolean(dish?.soupKg);bowl.pasta.count=pastaServed*5;
      // Convert the weighed cooked food to volume at the nominal density of soup (1 kg/L).
      // Invert the frustum's volume to place the meniscus against the actual ceramic profile.
      let low=0,high=0.078;
      for(let j=0;j<12;j++){
        const h=(low+high)/2,r=0.065+0.029*h/0.078;
        if(Math.PI*h*(0.065**2+0.065*r+r*r)/3<kg/1000)low=h;else high=h;
      }
      const radius=0.065+0.029*low/0.078;
      bowl.liquid.position.y=0.008+low;bowl.liquid.scale.set(radius,1,radius);
      const m=new Matrix4();
      for(let j=0;j<bowl.pasta.count;j++){
        const angle=j*2.39996,r=radius*0.83*Math.sqrt((j+0.5)/25);
        m.makeRotationX(Math.PI/2).multiply(new Matrix4().makeRotationZ(angle)).setPosition(r*Math.cos(angle),0.010+low,r*Math.sin(angle));
        bowl.pasta.setMatrixAt(j,m);
      }
      bowl.pasta.instanceMatrix.needsUpdate=true;bowl.pasta.computeBoundingSphere();
    }
    for(const [component,food] of this.panFood){
      const stock=batch.lots[component==="soup"?"soup-pan":"pasta-pan"].kg,portions=25-batch.portionsServed(component);
      const total=stock-(component==="pasta"&&!batch.pastaAtPass&&inSpoon===component&&portions?stock/portions:0);
      const pan=this.hotelInterior;
      const tilted=component==="soup"&&this.tools.soup.paintPan(total);
      food.position.y=0.0025+Math.min(pan.height,total/(1000*pan.width*pan.depth));
      food.visible=total>1e-6&&!tilted&&(component!=="pasta"||!this.pastaDrain.cookedPastaVisible);
    }
    this.soupSurface.visible=batch.startAt!=="pass"&&batch.soupKettle.contentsKg>0&&!this.soupTransfer.controlsKettle;
    // Catalog inside radius is 0.955 times the pot's nominal radius. Model the stirred food near 1 kg/L.
    this.soupSurface.position.y=0.012+Math.min(0.236,batch.soupKettle.contentsKg/(1000*Math.PI*0.148**2));
    const runoff=this.pastaDrain.separatedWaterKg;
    this.pastaWater.visible=runoff>0||batch.pasta.waterKg>0&&!batch.completed.has("drain");
    this.pastaWater.position.y=0.012+Math.min(0.155,(runoff||batch.pasta.waterKg+batch.pasta.foodKg)/(1000*Math.PI*0.1146**2));
    this.pastaContents.visible=batch.completed.has("pasta-in")&&!batch.completed.has("drain")&&this.pastaPour.snapshot().receivedKg===0;
    for(const [id,node] of this.cargo) {
      const lot=batch.lots[id];
      if(id==="soup-pan"&&this.tools.pan)continue;
      if(this.soupTransfer.ownsPhysical(id))continue;
      // Food inventory can reach zero on the last pour, but the 4-inch and 2-inch hotel pans stay on the steel.
      const onPass=id.endsWith("-pan")&&(lot.at==="pass"||lot.at==="served");
      const emptyCarrier=id==="produce"&&(this.vegetablePour.stationed||Boolean(lot.holder));
      const pastaTray=id==="dry-pasta"&&this.pastaPour.complete;
      const soupTray=(id==="base"||id==="beans")&&(this.soupAdditions.detached(id)||batch.startAt==="pass");
      const rawSide=id==="broccoli-stock"&&batch.side.stage==="steaming"&&lot.at==="in-pot";
      const usedCaddy=id==="side-dressing"&&this.broccoliFinish.complete;
      const finishing=this.broccoliFinish.ownsCargo&&(id==="broccoli-stock"||id==="side-dressing");
      node.visible=finishing||rawSide||usedCaddy||emptyCarrier||pastaTray||soupTray||onPass||id==="pasta-pan"&&lot.at==="pasta"||id==="soup-pan"&&lot.at==="soup"||lot.kg>0 && lot.at!=="in-pot" && lot.at!=="served";
      if(!node.visible)continue;
      if(finishing)continue;
      if(rawSide){
        const pose=this.held.get(id);
        if(pose){this.deposited.set(id,{at:"combi",pose});this.held.delete(id);}
        if(!this.deposited.has(id))this.seat(node,id,"combi");
        continue;
      }
      if(id==="side-dressing"&&lot.at==="sink"&&batch.side.completed.has("lemon-wash")&&!this.deposited.has(id)){
        // Washing changes the caddy contents at the sink. Keep the actual supported carrier pose.
        const carried=this.held.get("side-lemons");
        if(carried){this.deposited.set(id,{at:"sink",pose:carried});this.held.delete("side-lemons");}
      }
      if(id==="side-pan"&&lot.at==="combi"&&this.broccoliFinish.complete&&!this.deposited.has(id)){
        const pan=this.cargo.get("broccoli-stock")!;pan.updateWorldMatrix(true,false);
        this.deposited.set(id,{at:"combi",pose:kitchenLocalPoseFromThreeMatrix(pan.matrixWorld)});
      }
      if(pastaTray&&batch.startAt==="pass"&&!lot.holder){this.seat(node,id,"pasta");continue;}
      if(soupTray&&batch.startAt==="pass"&&!lot.holder){this.seat(node,id,"soup");continue;}
      if(!lot.holder && lot.at!=="in-pot"){
        const at=lot.at==="served"?"pass":lot.at;
        const pose=this.held.get(id);
        if(pose){this.deposited.set(id,{at,pose});this.held.delete(id);}
        const placed=this.deposited.get(id);
        if(placed?.at===at)this.applyPose(node,placed.pose);
        else this.seat(node,id,at);
      }
    }
    this.root.updateMatrixWorld(true);
    this.rinse.update(batch.rinseValveOpen,this.whole,batch.rinseFlowFraction,this.rinseObstructions);
  }
  rinseCoverage(){return this.rinse.exposure(this.whole,this.rinseObstructions);}
  private seatProbe=new Object3D();
  private seatOrigin=new Vector3();private seatUp=new Vector3();
  /** Only the steel blade and the row of four raw carrots under its edge can yield during an active cut. */
  cutContact(batch:KitchenMealService):FoodCutContact|null {
    const lot=batch.lots.produce;
    return this.tools.bladeInRow&&lot.at==="board"&&!lot.holder&&this.whole.visible?this.cutPair:null;
  }
  /** The accepted handling bar in renderer world coordinates. */
  cargoGripWorld(id:CargoId,out:Vector3,role?:MealRole):Vector3|null {
    const cargo=this.cargo.get(id);
    return cargo?cargoHandle(cargo,role)?.getWorldPosition(out)??null:null;
  }
  /** Translation from the accepted cargo origin to its nominal seat, in renderer world coordinates. */
  seatDelta(batch:KitchenMealService,a:MealAssignment,out:Vector3):Vector3|null {
    const id=batch.cargo(a.id),obj=id?this.cargo.get(id):null;
    if(!obj?.visible||!id)return null;
    this.seat(this.seatProbe,id,a.station);
    return out.copy(this.seatProbe.position).sub(obj.getWorldPosition(this.seatOrigin));
  }
  /** During a set-down the solver may stop the vessel on a different part of the supporting steel.
   * This geometric check is paired with a live upward contact at the assigned fixture by the workcell. */
  nearSeat(batch:KitchenMealService,a:MealAssignment):boolean {
    const id=batch.cargo(a.id);
    if(!id)return false;
    const obj=this.cargo.get(id);
    if(!obj?.visible)return false;
    this.seat(this.seatProbe,id,a.station);
    obj.getWorldPosition(this.seatOrigin);
    const d=this.seatOrigin,to=this.seatProbe.position;
    const up=obj.localToWorld(this.seatUp.set(0,1,0)).sub(d).normalize();
    // A shallow tray can settle in yaw. The rim must remain level enough to hold its contents.
    return Math.hypot(d.x-to.x,d.z-to.z)<=0.08 && Math.abs(d.y-to.y)<=0.012 && up.y>=Math.cos(8*Math.PI/180);
  }
  soupPassPlan(batch:KitchenMealService,a:MealAssignment) {
    if(a.id!=="soup-pass")return null;
    this.seat(this.seatProbe,"soup-pan",a.station);
    const grips=a.phase==="collect"?this.hotPan.grips():this.hotPan.gripsAt(this.seatProbe.position,this.seatProbe.quaternion);
    const held=batch.lots["soup-pan"].holder===a.worker;
    const stancePoint=grips.right.clone().lerp(grips.left,0.5);
    const pasta=this.deposited.get("pasta-pan");
    if(a.phase==="deliver"&&pasta?.at==="pass"&&!batch.lots["pasta-pan"].holder){
      // Keep the ladle's intended reach while there is room for the hand.
      // Both half hotels present their 265 mm side along the counter. If
      // less than 80 mm remains between rims, restore the full spacing.
      const {work,yaw}=this.stations.pass;
      const tangent=new Vector3(Math.sin(yaw),0,Math.cos(yaw));
      const [x,y]=pasta.pose.p;
      const along=(x-work[0])*tangent.x-(y-work[1])*tangent.z;
      const rimGapM=along-passAlongM["soup-pan"]-0.265;
      if(rimGapM<0.080){
        const shift=along-passAlongM["pasta-pan"];
        grips.right.addScaledVector(tangent,shift);
        grips.left.addScaledVector(tangent,shift);
      }
    }
    return {key:"soup-pan/"+a.phase,toolId:"soup-pan" as const,gesture:"touch" as const,held,
      preserveGripDuringWalk:held,target:grips.right,leftTarget:grips.left,stancePoint};
  }
  /** Stage the pinch one knob radius back, level with the centre of the brush handle. */
  boardBrushEntry() {
    return this.boardHandle.localToWorld(new Vector3(-brushPinchOffsetM-brushKnobRadiusM,0,0));
  }
  /** P05 at the high range valve. Keep the curled ring finger below the ball
   * while the middle pad of the index approaches its lower face. */
  shortCookFillerPinch() {
    return this.fillerValve.localToWorld(new Vector3(-.029, -.042, 0));
  }
  targetFor(batch:KitchenMealService,a:MealAssignment,out:Vector3,role?:MealRole,raisedBail=false) {
    const tool=this.tools.plan(batch,a)??this.soupPassPlan(batch,a);if(tool)return out.copy(tool.target);
    // The pinch marker sits behind the skin of the bent index. Approach the exposed face with the marker on the aisle side.
    // Press the exposed lower flank of the ball. This keeps the neighbouring
    // middle knuckle clear while the index takes the spring load.
    if(a.id==="water")return this.fillerValve.localToWorld(out.set(-0.059,-0.012,-0.008));
    // The human pinch socket sits behind and above its working index. Present that
    // fingertip to the underside, where its force can open this horizontal-axis paddle.
    if(a.id==="wash")return role==="cook" ? this.rinse.lever.localToWorld(out.set(-.047,-.013,0)) : this.rinse.lever.getWorldPosition(out);
    if(a.id==="board-setup")return this.boardHandle.localToWorld(out.set(-brushPinchOffsetM,0.016,0));
    const id=batch.cargo(a.id), obj=id && this.cargo.get(id);
    const dock=this.stations[a.station];
    if(id && obj){
      const grip=raisedBail?obj.getObjectByName("meal_grip_cook"):cargoHandle(obj,role);
      if(!grip)throw new Error("Missing cooking vessel handle on "+id);
      if(a.phase==="collect")grip.getWorldPosition(out);
      else {this.seat(this.seatProbe,id,a.station,role);this.seatProbe.localToWorld(out.copy(grip.position));}
      return out;
    }
    const [x,y,z]=dock.work,near=a.station==="board"?0.075:0.12;
    return out.set(x-near*Math.cos(dock.yaw),z+(a.station==="soup"||a.station==="pasta"?0.18:0.04),-y+near*Math.sin(dock.yaw));
  }
  physical(batch:KitchenMealService,proposals:readonly StaffMotionProposal[]=[]):PhysicalProp[] {
    const soupCarrier=proposals.find(p=>p.staff_id===batch.lots["soup-pan"].holder);
    const rows:PhysicalProp[]=[...this.fixed.filter(p=>p.mesh.visible&&!this.soupTransfer.ownsPhysical(p.id)&&(p.mesh.parent!==this.family||this.family.visible)),
      ...this.tools.physical(proposals),...this.stirring.physical(proposals).filter(p=>p.id!=="stove-ladle-soup"||!this.soupTransfer.controlsOriginal),...this.soupTransfer.physical(proposals),
      ...this.pastaPour.physical(proposals),...this.pastaDrain.physical(proposals),...this.soupAdditions.physical(proposals).filter(p=>!this.soupTransfer.ownsPhysical(p.id)),...this.broccoliFinish.physical(proposals),
      ...Array.from(this.cargo,([id,mesh])=>({id,mesh,holder:batch.lots[id].holder,
        motion:id==="soup-pan"&&soupCarrier?this.hotPan.motion(soupCarrier):undefined,
        variant:id==="side-pan"?String(mesh.userData.portions):(id==="base"||id==="beans")&&this.soupAdditions.detached(id)?"without can":id==="dry-pasta"&&this.pastaPour.oilDetached?"without oil or carton":id==="dry-pasta"&&this.pastaPour.detached?"without carton":
          id==="produce"&&this.diced.visible?"cut/"+this.vegetablePour.onTray:"raw"})).filter(p=>p.mesh.visible&&!(p.id==="soup-pan"&&this.tools.pan)&&!this.soupTransfer.ownsPhysical(p.id)&&!(this.broccoliFinish.ownsCargo&&(p.id==="broccoli-stock"||p.id==="side-dressing")))];
    for(const [id,part] of this.kettleLids){
      const lid=part.mesh;
      if(!lid.visible){part.clearMotion();continue;}
      const i=rows.findIndex(row=>row.id===id);
      if(i<0)continue;
      const pot=rows[i]!;
      if(part.fitted()){
        // A seated, stationary lid moves with the complete pot, including any mounted rests.
        rows[i]={...pot,variant:(pot.variant??"")+" / fitted lid",fittedLid:part};
      }else{
        rows[i]={...pot,separateLid:lid};
        rows.push({id:id+"-lid",mesh:lid,holder:null,movableLid:part});
      }
    }
    return rows;
  }
  private produceLoad(foodKg:number,diced:boolean) {
    const {tare,chute,rawCentre}=this.produceMass;
    let kg=tare.kg;
    const moment=tare.moment.clone();
    if(diced){
      moment.add(chute.moment);
      kg+=chute.kg+this.vegetablePour.carriedKg(foodKg,moment);
    }else{
      moment.addScaledVector(rawCentre,foodKg);
      kg+=foodKg;
    }
    return {kg,centre:this.cargo.get("produce")!.localToWorld(moment.divideScalar(kg)),size_m:this.carrySizes.get("produce")!};
  }
  /** World-space position of a cargo prop's secondary left-hand cook pour grip anchor, when fitted. */
  cargoLeftGripWorld(id:CargoId,target:Vector3):Vector3|null {
    const obj=this.cargo.get(id),anchor=obj?.getObjectByName("meal_grip_cook_left");
    if(!obj||!anchor)return null;
    obj.updateWorldMatrix(true,true);
    return anchor.getWorldPosition(target);
  }
  /** World-space position of a cargo prop's upper-left cook free-carry grip anchor, when fitted. */
  cargoCarryLeftGripWorld(id:CargoId,target:Vector3):Vector3|null {
    const obj=this.cargo.get(id),anchor=obj?.getObjectByName("meal_grip_cook_carry_left");
    if(!obj||!anchor)return null;
    obj.updateWorldMatrix(true,true);
    return anchor.getWorldPosition(target);
  }
  /** Exact tray-local kitchen-axis mass, COM, and 3x3 inertia tensor of the produce carrier + remaining food. */
  produceDynamicsLocal(foodKg:number,diced:boolean):{kg:number;comLocalKitchen:[number,number,number];inertiaLocal:SymInertia3} {
    const {tare,chute,rawCentre}=this.produceMass;
    let kg=tare.kg;
    const moment=tare.moment.clone();
    const I:SymInertia3=[...tare.inertiaOrigin];
    if(diced){
      moment.add(chute.moment);
      for(let i=0;i<6;i++)I[i]!+=chute.inertiaOrigin[i]!;
      kg+=chute.kg+this.vegetablePour.carriedKg(foodKg,moment,I);
    }else{
      moment.addScaledVector(rawCentre,foodKg);
      const x=rawCentre.x,y=-rawCentre.z,z=rawCentre.y;
      I[0]+=foodKg*(y*y+z*z);I[1]+=foodKg*(x*x+z*z);I[2]+=foodKg*(x*x+y*y);
      I[3]-=foodKg*x*y;I[4]-=foodKg*x*z;I[5]-=foodKg*y*z;
      kg+=foodKg;
    }
    const comThree=moment.divideScalar(kg);
    const comLocalKitchen:[number,number,number]=[comThree.x,-comThree.z,comThree.y];
    return {kg,comLocalKitchen,inertiaLocal:shiftInertiaToCom(I,comLocalKitchen,kg)};
  }
  loadFor(batch:KitchenMealService,owner:string):{kg:number;centre:Vector3;size_m?:[number,number,number]}|null {
    const finishing=this.tools.pan;
    if(finishing?.held&&finishing.worker===owner){
      const steel=finishing.source;
      const size=new Box3().setFromObject(steel).getSize(new Vector3());
      return {kg:batch.soup.contentsKg+0.82*this.tareScale,centre:steel.localToWorld(new Vector3(0,0.045,0)),size_m:[size.z,size.x,size.y]};
    }
    const accessory=this.pastaPour.loadFor(owner)??this.pastaDrain.loadFor(owner)??this.soupAdditions.loadFor(owner)??this.soupTransfer.loadFor(owner)??this.broccoliFinish.loadFor(owner);if(accessory)return accessory;
    for(const [id,mesh] of this.cargo)if(batch.lots[id].holder===owner){
      if(id==="produce")return this.produceLoad(batch.lots.produce.kg,this.diced.visible);
      // Nominal tare of the stainless hotel pan or small ingredient tray in kg.
      const tare=(id.endsWith("pan")||id==="broccoli-stock"?0.82:0.28)*this.tareScale;
      const packaging=id==="dry-pasta"?this.pastaPour.bottleTareKg+(this.pastaPour.detached?0:this.pastaPour.cartonTareKg):0;
      const centre=mesh.localToWorld(new Vector3(0,id.endsWith("pan")?0.054:0.045,0));
      return {kg:batch.lots[id].kg+tare+packaging,centre,size_m:this.carrySizes.get(id)};
    }
    return null;
  }
}
