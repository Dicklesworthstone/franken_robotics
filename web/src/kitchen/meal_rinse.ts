import {CylinderGeometry,Group,Mesh,MeshBasicMaterial,MeshStandardMaterial,Object3D,Raycaster,SphereGeometry,Vector3} from "three";

const steel=new MeshStandardMaterial({color:0xb9c8cd,metalness:0.78,roughness:0.30});
const rubber=new MeshStandardMaterial({color:0x313638,roughness:0.68});
const cold=new MeshStandardMaterial({color:0x427c9c,metalness:0.23,roughness:0.43});
const water=new MeshBasicMaterial({color:0x8bcbd3,transparent:true,opacity:0.67,depthWrite:false});
const up=new Vector3(0,1,0);
const v=(x:number,y:number,z:number)=>new Vector3(x,y,z);
// NSF-VEG-PREP-SINK-48IN pitches its 579 mm right-hand drainboard 15 mm toward the bowl.
// The service tray is centred at fixture x = .900 m, 260 mm outboard of the weld.
const drainboardSlope=.015/(1.219-.640), trayDeckRise=.260*drainboardSlope;

function connect(m:Mesh,a:Vector3,b:Vector3){
  const d=b.clone().sub(a),length=d.length();
  m.position.copy(a).lerp(b,0.5);m.scale.y=length;
  if(length>0)m.quaternion.setFromUnitVectors(up,d.divideScalar(length));
}
function pipe(parent:Object3D,a:Vector3,b:Vector3,r:number,mat=steel){
  const m=new Mesh(new CylinderGeometry(r,r,1,10),mat);connect(m,a,b);parent.add(m);return m;
}

export function seatOnPrepDrainboard(node:Object3D) {
  node.position.y+=trayDeckRise;
  node.rotateX(-Math.atan(drainboardSlope));
}

/** A tee on FrankenSim's original faucet feeds an overhead spray arm. The end of its separate control
 * lever faces the aisle beside the tray. Local X points into the drainboard, local Z along its right edge. */
export class MealRinse {
  readonly equipment=new Group();readonly channels=new Group();readonly spray=new Group();
  readonly lever:Mesh;readonly head:Mesh;readonly strainer=new Object3D();
  private endpoint=new Vector3();private trigger=new Group();
  private jets:{water:Mesh;offset:Vector3;stop?:Vector3}[]=[];
  private runoff:Mesh;private readonly ray=new Raycaster();private readonly from=new Vector3();private readonly toward=new Vector3();
  constructor(){
    this.equipment.name="rinse-sprayer";this.channels.name="drainboard runnels";this.spray.name="rinse-water";
    // The donor mixer's fixed shank is at fixture [x=.335, depth=.698, h=1.060].
    const builtInTap=v(0.488,0.146,-0.565),tapStand=v(0.32,0.153,0.229),top=v(0.32,0.335,0.229);
    pipe(this.equipment,builtInTap,tapStand,0.009);pipe(this.equipment,tapStand,top,0.013);
    const flangeY=trayDeckRise+0.229*drainboardSlope;
    pipe(this.equipment,v(0.32,flangeY,0.229),tapStand,0.014);
    const flange=new Mesh(new CylinderGeometry(0.032,0.037,0.012,18),steel);flange.position.set(0.32,flangeY+0.006,0.229);
    flange.rotation.x=-Math.atan(drainboardSlope);this.equipment.add(flange);
    pipe(this.equipment,top,v(0.082,0.335,0.229),0.012);
    pipe(this.equipment,v(0.082,0.335,0.229),v(-0.005,0.335,0),0.012);
    this.head=new Mesh(new CylinderGeometry(0.015,0.029,0.034,20),rubber);
    this.head.name="spray rose";this.head.position.set(-0.005,0.318,0);this.equipment.add(this.head);
    // A paddle lever opens this pressurized branch without moving the hand into the loaded dish.
    const valve=v(-0.048,0.145,0.229);
    pipe(this.equipment,tapStand,valve,0.011);this.trigger.position.copy(valve);this.equipment.add(this.trigger);
    pipe(this.trigger,v(0,0,0),v(-0.040,-0.004,0),0.009);
    this.lever=new Mesh(new SphereGeometry(0.019,12,8),cold);this.lever.scale.set(0.86,0.86,1.18);
    this.lever.name="rinse-trigger";this.lever.position.set(-0.042,-0.004,0);this.trigger.add(this.lever);
    // The drain and its perforated plate are drawn by the fixture. This datum is its central cap.
    this.strainer.name="basin strainer";this.strainer.position.set(.125,-.3256,-.565);this.channels.add(this.strainer);
    const stream=(r:number)=>{const m=new Mesh(new CylinderGeometry(r,r,1,6),water);this.spray.add(m);return m;};
    for(let i=0;i<7;i++){
      const a=2*Math.PI*i/6;
      this.jets.push({water:stream(0.0018),offset:i===6?v(0,0,0):v(0.048*Math.cos(a),0,0.063*Math.sin(a))});
    }
    // The runoff first crosses the drainboard channel, then falls into the existing basin and drains.
    this.runoff=stream(0.0035);
    connect(stream(0.005),v(0,0.002,-0.285),v(0,-0.329,-0.322));
    connect(stream(0.0035),v(0,-0.329,-0.322),this.strainer.position);
    this.spray.visible=false;
  }
  private aim(offset:Vector3) {
    this.from.copy(offset).multiplyScalar(.26);this.from.y=-.017;
    this.head.localToWorld(this.from);
    this.toward.copy(offset);this.toward.y=-.257;
    this.head.localToWorld(this.toward).sub(this.from).normalize();
    this.ray.set(this.from,this.toward);
  }
  /** With no tray, find the first actual steel surface under each fixed jet. */
  fitSink(sink:Object3D) {
    this.ray.layers.enableAll();
    sink.updateWorldMatrix(true,true);
    for(const jet of this.jets) {
      this.aim(jet.offset);this.ray.far=2;
      jet.stop=this.ray.intersectObject(sink,true)[0]?.point;
    }
  }
  /** Fraction of the seven fixed shower streams intercepted by the actual food and tray. */
  exposure(tray:Object3D) {
    let caught=0;
    for(const jet of this.jets) {
      if(!jet.stop){jet.water.visible=false;continue;}
      this.aim(jet.offset);
      this.ray.far=this.from.distanceTo(jet.stop);
      const hit=tray.visible ? this.ray.intersectObject(tray,true)[0] : undefined;
      if(hit)caught++;
      jet.water.visible=true;
      connect(jet.water,this.spray.worldToLocal(this.from),this.spray.worldToLocal(this.endpoint.copy(hit?.point??jet.stop)));
    }
    return caught/this.jets.length;
  }
  update(open:boolean,tray:Object3D){
    this.trigger.rotation.z=open?-0.15:0;
    this.spray.visible=open;if(!open)return;
    const fraction=this.exposure(tray);
    for(const part of this.spray.children.slice(this.jets.length))part.visible=fraction>0;
    const outlet=tray.getObjectByName("produce drain")!;
    const start=this.spray.worldToLocal(outlet.getWorldPosition(this.endpoint));
    connect(this.runoff,start,v(0,0.002,-0.285));
  }
}
