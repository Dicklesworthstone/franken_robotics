import { Box3, BoxGeometry, BufferAttribute, Group, LatheGeometry, Matrix4, Mesh, MeshPhysicalMaterial, MeshStandardMaterial, Object3D, Quaternion, Raycaster, Vector2, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import { shapesFromObject, type LinkMotion, type RigidPose, type SolidShape, type Vec3 } from "./spatial_contacts";

export type MealUtensilKind="knife"|"ladle";

/** The original NSF equipment exports brushed steel without its tangent frame.
 * Use the metric face projections of FrankenSim kitchen-web's shop.boxUVs. */
export function fitCookwareGrain(asset: Object3D) {
  asset.traverse(node => {
    if (!(node instanceof Mesh) || !(node.material instanceof MeshPhysicalMaterial) ||
        node.material.name !== "brushed_ss304" || node.material.anisotropy <= 0) return;
    const geometry = node.geometry;
    if (geometry.hasAttribute("uv") || geometry.hasAttribute("tangent")) return;
    const position = geometry.getAttribute("position"), normal = geometry.getAttribute("normal");
    if (!position || !normal) return;
    const uv = new BufferAttribute(new Float32Array(position.count * 2), 2);
    for (let i = 0; i < position.count; i++) {
      const x = Math.abs(normal.getX(i)), y = Math.abs(normal.getY(i)), z = Math.abs(normal.getZ(i));
      if (y >= x && y >= z) uv.setXY(i, position.getX(i), position.getZ(i));
      else if (x >= z) uv.setXY(i, position.getZ(i), position.getY(i));
      else uv.setXY(i, position.getX(i), position.getY(i));
    }
    geometry.setAttribute("uv", uv);
  });
  return asset;
}

export type UtensilUse="chop"|"stir"|"scoop"|"pour"|"carry";
type Socket="pinch_grip_R"|"grip_R"|"claw_zone_L"|"pour_target"|"blade_edge"|"blade_belly"|"blade_tip"|"blade_heel";
type HandFrame={root:Pick<StaffFrame["root"],"yaw">;sockets:Pick<StaffFrame["sockets"],"pinch_grip_R"|"grip_R">};
const up=new Vector3(0,1,0), one=new Vector3(1,1,1);
const clamp=(n:number,lo:number,hi:number)=>Math.max(lo,Math.min(hi,n));
const inThree=(p:Vec3)=>new Vector3(p[0],p[2],-p[1]);
const asKitchenPose=(p:Vector3,q:Quaternion):RigidPose=>({p:[p.x,-p.z,p.y],q:[q.x,-q.z,q.y,q.w]});
const asThreeRotation=(p:RigidPose)=>new Quaternion(p.q[0],p.q[2],-p.q[1],p.q[3]);

// Source coordinates in metres from FrankenSim assets/kitchens/equipment/<id>.scene3d.v1.json.
// Blade tip, middle and heel lie along the lower edge of the source GLB's actual 0.21775 m steel face.
const catalog:Record<MealUtensilKind,{id:string; grip:Socket; sockets:Partial<Record<Socket,Vec3>>}>={
  knife:{id:"NSF-CHEF-KNIFE-8IN",grip:"pinch_grip_R",sockets:{
    pinch_grip_R:[0.02496,0.22975,0.011],grip_R:[0.02496,0.29275,0.011],claw_zone_L:[0.024,0.0762125,0.011],
    blade_tip:[0,0,0.011],blade_belly:[0,0.033,0.011],blade_edge:[0,0.108875,0.011],blade_heel:[0,0.21775,0.011]}},
  ladle:{id:"NSF-LADLE-8OZ",grip:"grip_R",sockets:{grip_R:[0.051,0.2769,0.062],pour_target:[0.051,0.051,0.048]}},
};

// In the source GLB the 12-sided, 102 mm steel bowl is solid-capped at its pour socket.
// These inner radii and heights from the bottom fit inside the measured exterior and enclose
// 236.68 mL to the rim, matching the catalog's eight US fluid ounces (236.59 mL).
export const cupProfile=[[0,0.002],[0.021,0.003],[0.031,0.006],[0.039,0.015],[0.043,0.026],[0.047,0.040],[0.0498,0.048]] as const;

/** Free surface in the upright catalog bowl, relative to the authored pour socket. */
export function ladleLiquidSurface(volumeM3:number){
  if(!Number.isFinite(volumeM3)||volumeM3<0)throw new RangeError("Invalid ladle contents");
  let remaining=volumeM3;
  for(let i=1;i<cupProfile.length;i++){
    const [r0,y0]=cupProfile[i-1]!,[r1,y1]=cupProfile[i]!,depth=y1-y0;
    // The area of a regular dodecagon at circumradius r is exactly 3r².
    const volume=(f:number)=>{const r=r0+(r1-r0)*f;return f*depth*(r0*r0+r0*r+r*r);};
    const layer=volume(1);
    if(remaining<=layer){
      let lo=0,hi=1;for(let n=0;n<22;n++){const mid=(lo+hi)/2;if(volume(mid)<remaining)lo=mid;else hi=mid;}
      const f=(lo+hi)/2;
      return {radius:r0+(r1-r0)*f,y:y0+depth*f-0.048};
    }
    remaining-=layer;
  }
  return {radius:0.0498,y:0};
}

function openLadleBowl(model:Object3D) {
  const body=model.getObjectByName("asset_nsf_ladle_8oz");
  if(!(body instanceof Mesh))throw new Error("Catalog ladle mesh is missing");
  const geo=body.geometry.clone(),pos=geo.getAttribute("position"),index=geo.getIndex()!;
  const socket=inThree(catalog.ladle.sockets.pour_target!),triangles:number[]=[];
  for(let i=0;i<index.count;i+=3){
    const a=index.getX(i),b=index.getX(i+1),c=index.getX(i+2);
    if([a,b,c].every(v=>Math.abs(pos.getY(v)-socket.y)<1e-6))continue;
    triangles.push(a,b,c);
  }
  if(triangles.length!==index.count-36)throw new Error("Unexpected catalog ladle opening");
  geo.setIndex(triangles);body.geometry=geo;
  const profile=[new Vector2(0.051,socket.y),...Array.from(cupProfile,([r,y])=>new Vector2(r,y)).reverse()];
  const inside=new Mesh(new LatheGeometry(profile,12),body.material);
  inside.name="pressed eight-ounce interior";inside.position.set(socket.x,0,socket.z);
  inside.castShadow=true;inside.receiveShadow=true;body.add(inside);
}

/** The pressed-steel cup has a solid bottom and a wall at each side of every
 * dodecagonal layer. A single convex hull across its exterior would fill it. */
function ladleSteel(exterior:SolidShape[],rim:Vector3):SolidShape[] {
  const outer=exterior.find(s=>s.kind==="hull" && s.points.some(p=>p[2]<rim.y-0.0479));
  if(!outer || outer.kind!=="hull")throw new Error("Missing catalog ladle bowl");
  const bottom=Math.min(...outer.points.map(p=>p[2])),height=rim.y-bottom;
  const endRadius=(z:number)=>Math.max(...outer.points.filter(p=>Math.abs(p[2]-z)<1e-6)
    .map(p=>Math.hypot(p[0]-rim.x,p[1]+rim.z)));
  const heel=endRadius(bottom),lip=endRadius(rim.y);
  if(!(height>0 && lip>heel && heel>0))throw new Error("Invalid catalog ladle rings");
  const outside=(y:number)=>heel+(lip-heel)*y/height;
  const point=(r:number,y:number,i:number):Vec3=>{
    const a=i*Math.PI/6;
    return [rim.x+r*Math.sin(a),-rim.z-r*Math.cos(a),bottom+y];
  };
  const baseY=cupProfile[0][1];
  const base:SolidShape={kind:"hull",points:Array.from({length:12},(_,i)=>
    [point(heel,0,i),point(outside(baseY),baseY,i)]).flat()};
  const steel=exterior.map(s=>s===outer?base:s);
  for(let j=1;j<cupProfile.length;j++){
    const low=cupProfile[j-1]!,high=cupProfile[j]!;
    for(let i=0;i<12;i++){
      const points:Vec3[]=[];
      for(const [r,y] of [low,high])for(const sector of [i,i+1]){
        points.push(point(r,y,sector),point(outside(y),y,sector));
      }
      steel.push({kind:"hull",points});
    }
  }
  return steel;
}

/** The render mesh and collision solids share a local origin at the catalogued grasp socket. */
export class MealUtensil {
  readonly mesh=new Group();
  private readonly sockets=new Map<Socket,Object3D>();
  private readonly bounds=new Box3();
  private readonly exterior:SolidShape[];
  static async load(kind:MealUtensilKind, read?:(id:string)=>Promise<Object3D>){
    const id=catalog[kind].id;
    const model=read?await read(id):(await new GLTFLoader().loadAsync("/kitchen/meal/"+id+".glb")).scene;
    return new MealUtensil(kind,fitCookwareGrain(model));
  }
  private constructor(readonly kind:MealUtensilKind,model:Object3D) {
    const asset=catalog[kind], grip=inThree(asset.sockets[asset.grip]!);
    this.mesh.name=asset.id;
    const relative=new Group();
    relative.position.copy(grip).negate();relative.add(model);this.mesh.add(relative);
    model.traverse(node=>{if(node instanceof Mesh){node.castShadow=true;node.receiveShadow=true;}});
    for(const [name,point] of Object.entries(asset.sockets)) {
      const socket=new Object3D();socket.name=name;socket.position.copy(inThree(point)).sub(grip);
      this.mesh.add(socket);this.sockets.set(name as Socket,socket);
    }
    this.bounds.setFromObject(this.mesh,true);
    if(this.bounds.isEmpty())throw new Error("Empty catalog utensil "+asset.id);
    this.exterior=shapesFromObject(this.mesh);
    this.mesh.userData.contactShapes=kind==="ladle"?ladleSteel(this.exterior,this.socket("pour_target").position):this.exterior;
    if(kind==="ladle")openLadleBowl(model);
  }
  private socket(name:Socket) {
    const found=this.sockets.get(name);
    if(!found)throw new RangeError(this.kind+" has no "+name+" socket");
    return found;
  }
  socketWorld(name:Socket,out:Vector3) {return this.socket(name).getWorldPosition(out);}

  /** Minimum inclination of the published handle to keep the hand above a known serving-pan rim. */
  scoopPitchForRise(rise:number){
    if(!Number.isFinite(rise))throw new RangeError("Invalid ladle clearance");
    const rim=this.socket("pour_target").position,length=Math.hypot(rim.y,rim.z);
    return clamp(Math.asin(clamp(rise/length,-1,1))-Math.atan2(-rim.y,rim.z),0.37,0.70);
  }
  /** World offset from the pouring socket to the metal nearest a supporting plane. */
  lowestPointFromRim(pose:RigidPose,out:Vector3,normal=up){
    const rotation=asThreeRotation(pose),vertical=normal.clone().applyQuaternion(rotation.clone().invert());
    let lowest=Infinity,count=0;
    for(const s of this.exterior)if(s.kind==="hull")for(const [x,y,z] of s.points){
      const h=x*vertical.x+z*vertical.y-y*vertical.z;
      if(h<lowest-1e-8){lowest=h;out.set(x,z,-y);count=1;}
      else if(Math.abs(h-lowest)<1e-8){out.x+=x;out.y+=z;out.z-=y;count++;}
    }
    if(!count)throw new Error("Catalog utensil has no metal hull");
    return out.divideScalar(count).sub(this.socket("pour_target").position).applyQuaternion(rotation);
  }
  depthBelowRim(pose:RigidPose){return -this.lowestPointFromRim(pose,new Vector3()).y;}
  /** Kitchen-frame pose, pure at either end of a swept proposal. The knife rocks about the board when its
   * real pinch is in reach of the supplied plane. The ladle levels as the accepted hand lifts on a scoop. */
  heldPose(frame:HandFrame,use:UtensilUse,boardY?:number,minScoopPitch=0.37,knifeYaw=0):RigidPose {
    if((use==="chop")!==(this.kind==="knife"))throw new RangeError("Invalid gesture for "+this.kind);
    if(boardY!==undefined&&!Number.isFinite(boardY))throw new RangeError("Invalid board height");
    if(!Number.isFinite(minScoopPitch)||minScoopPitch<0||minScoopPitch>0.70)throw new RangeError("Invalid ladle inclination");
    if(!Number.isFinite(knifeYaw))throw new RangeError("Invalid knife angle");
    const pinch=inThree(frame.sockets.pinch_grip_R), lower=inThree(frame.sockets.grip_R);
    const yaw=frame.root.yaw+(this.kind==="knife"?knifeYaw:0);
    const fwd=new Vector3(Math.cos(yaw),0,-Math.sin(yaw));
    const across=new Vector3().crossVectors(up,fwd);
    let dip:number, roll=0;
    if(use==="chop") {
      const tip=this.socket("blade_tip").position;
      dip=boardY===undefined?0.10:Math.asin(clamp((pinch.y-boardY)/Math.hypot(tip.x,tip.z),-1,1))-
        Math.atan2(-tip.x,tip.z);
      dip=clamp(dip,0,Math.PI/4);
    } else {
      const line=pinch.clone().sub(lower);
      const inclination=Math.atan2(line.y,Math.hypot(line.x,line.z));
      // When walking, keep the forward end slightly raised and unrolled. The half-filled ladle stays
      // upright and follows the cook's facing as the arm clears the vessel's side and adjacent bowls.
      dip=use==="carry"?-0.12:use==="stir"?1.08:use==="pour"?0.20:Math.max(minScoopPitch,clamp(1.42-inclination,0.37,0.68));
      // Tilt through at least 63 degrees on a pour: cooked florets must clear the lip even at the far row.
      if(use==="pour")roll=clamp(0.82+0.40*inclination,1.10,1.32);
    }
    const forward=fwd.multiplyScalar(Math.cos(dip)).addScaledVector(up,-Math.sin(dip));
    const normal=new Vector3().crossVectors(forward,across);
    const basis=use==="chop"?new Matrix4().makeBasis(normal,across.clone().negate(),forward):
      new Matrix4().makeBasis(across,normal,forward);
    const q=new Quaternion().setFromRotationMatrix(basis);
    if(roll)q.multiply(new Quaternion().setFromAxisAngle(new Vector3(0,0,1),roll));
    return asKitchenPose(pinch,q);
  }

  heldMotion(p:StaffMotionProposal,use:UtensilUse,boardY?:number,minScoopPitch=0.37,knifeYaw=0):LinkMotion {
    return {from:this.heldPose({root:p.from,sockets:p.sockets_from},use,boardY,minScoopPitch,knifeYaw),
      to:this.heldPose({root:p.to,sockets:p.sockets_to},use,boardY,minScoopPitch,knifeYaw)};
  }

  /** Put the CAD's lowest metal or polymer point on the work surface, centered over this Three world point.
   * The knife lies flat; the ladle sits bowl-up. The long axis points in the supplied kitchen yaw. */
  parkedPose(surface:Vector3,yaw:number):RigidPose {
    const q=new Quaternion().setFromAxisAngle(up,yaw+Math.PI/2);
    const support=this.bounds.getCenter(new Vector3());support.y=this.bounds.min.y;
    return asKitchenPose(surface.clone().sub(support.applyQuaternion(q)),q);
  }

  /** Support the blade on an encapsulated magnetic rail, or the bowl in a two-saddle ladle stand.
   * In both cases the actual pinch hangs free of the stand, high enough for the cook's posed palm. */
  rack(surface:Vector3,yaw:number){
    const knife=this.kind==="knife",rack=new Group();
    const pose=this.parkedPose(surface.clone().addScaledVector(up,knife?0.235:0.105),yaw);
    const origin=inThree(pose.p),bottom=surface.y-origin.y;
    const steel=new MeshStandardMaterial({color:0xa0b2b9,roughness:0.33,metalness:0.7});
    const liner=new MeshStandardMaterial({color:knife?0x394543:0x49484b,roughness:0.67});
    function box(w:number,h:number,d:number,x:number,y:number,z:number,mat:MeshStandardMaterial,name:string){
      const m=new Mesh(new BoxGeometry(w,h,d),mat);m.name=name;m.position.set(x,y,z);rack.add(m);return m;
    }
    const supports=knife?[0.175,0.215]:[0.200,0.244],mid=(supports[0]!+supports[1]!)/2;
    box(knife?0.073:0.096,0.005,knife?0.152:0.121,0,bottom+0.0025,mid,steel,"counter shoe");
    this.mesh.updateWorldMatrix(true,true);
    const inverse=this.mesh.matrixWorld.clone().invert(),worldUp=up.clone().transformDirection(this.mesh.matrixWorld);
    for(const z of supports){
      // Measure the underside of the published GLB at each support instead of assuming a blade gauge or bowl depth.
      const rayStart=this.mesh.localToWorld(new Vector3(0,this.bounds.min.y-0.02,z));
      const hit=new Raycaster(rayStart,worldUp).intersectObject(this.mesh,true)[0];
      if(!hit)throw new Error("No catalog utensil over its support");
      const underside=hit.point.applyMatrix4(inverse).y,postHeight=underside-bottom-0.014;
      for(const x of [-0.017,0.017])box(0.007,postHeight,0.010,x,bottom+0.005+postHeight/2,z,steel,"rack support");
      box(knife?0.050:0.045,0.006,0.016,0,underside-0.006,z,steel,"saddle backing");
      box(knife?0.048:0.044,0.003,0.015,0,underside-0.0015,z,liner,knife?"magnetic blade rail":"bowl seat");
    }
    rack.position.copy(origin);rack.quaternion.copy(asThreeRotation(pose));
    return {rack,pose};
  }

  /** Hand target for an actual tool edge or bowl rim to reach a desired Three world point at this orientation. */
  pinchForWorkPoint(target:Vector3,pose:RigidPose,out:Vector3,point:Socket=this.kind==="knife"?"blade_edge":"pour_target") {
    const local=this.socket(point).position;
    return out.copy(local).applyQuaternion(asThreeRotation(pose)).negate().add(target);
  }

  /** Draw the same accepted kitchen-frame pose as the contact solver, including a clipped stroke. */
  applyPose(pose:RigidPose) {
    const world=new Matrix4().compose(inThree(pose.p),asThreeRotation(pose),one);
    const parent=this.mesh.parent;
    if(parent){parent.updateWorldMatrix(true,false);world.premultiply(parent.matrixWorld.clone().invert());}
    world.decompose(this.mesh.position,this.mesh.quaternion,this.mesh.scale);
    this.mesh.updateWorldMatrix(false,true);
  }
}
