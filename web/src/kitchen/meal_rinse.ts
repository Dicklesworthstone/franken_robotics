import {BoxGeometry,CylinderGeometry,Group,Mesh,MeshBasicMaterial,MeshStandardMaterial,Object3D,SphereGeometry,Vector3} from "three";

const steel=new MeshStandardMaterial({color:0xb9c8cd,metalness:0.78,roughness:0.30});
const rubber=new MeshStandardMaterial({color:0x313638,roughness:0.68});
const cold=new MeshStandardMaterial({color:0x427c9c,metalness:0.23,roughness:0.43});
const water=new MeshBasicMaterial({color:0x8bcbd3,transparent:true,opacity:0.67,depthWrite:false});
const up=new Vector3(0,1,0);
const v=(x:number,y:number,z:number)=>new Vector3(x,y,z);

function connect(m:Mesh,a:Vector3,b:Vector3){
  const d=b.clone().sub(a),length=d.length();
  m.position.copy(a).lerp(b,0.5);m.scale.y=length;
  m.quaternion.setFromUnitVectors(up,d.divideScalar(length));
}
function pipe(parent:Object3D,a:Vector3,b:Vector3,r:number,mat=steel){
  const m=new Mesh(new CylinderGeometry(r,r,1,10),mat);connect(m,a,b);parent.add(m);return m;
}
function sheet(parent:Object3D,w:number,h:number,d:number,at:Vector3,mat=steel){
  const m=new Mesh(new BoxGeometry(w,h,d),mat);m.position.copy(at);parent.add(m);return m;
}

/** A tee on FrankenSim's original faucet feeds an overhead spray arm. The end of its separate control
 * lever faces the aisle beside the tray. Local X points into the drainboard, local Z along its right edge. */
export class MealRinse {
  readonly equipment=new Group();readonly channels=new Group();readonly spray=new Group();
  readonly lever:Mesh;readonly head:Mesh;readonly strainer:Mesh;
  private endpoint=new Vector3();private trigger=new Group();
  private jets:{water:Mesh;offset:Vector3}[]=[];private runoff:Mesh;
  constructor(){
    this.equipment.name="rinse-sprayer";this.channels.name="drainboard runnels";this.spray.name="rinse-water";
    const builtInTap=v(0.47,0.153,-0.58),tapStand=v(0.32,0.153,0.229),top=v(0.32,0.335,0.229);
    pipe(this.equipment,builtInTap,tapStand,0.009);pipe(this.equipment,tapStand,top,0.013);
    pipe(this.equipment,v(0.32,0,0.229),tapStand,0.014);
    const flange=new Mesh(new CylinderGeometry(0.032,0.037,0.012,18),steel);flange.position.set(0.32,0.006,0.229);this.equipment.add(flange);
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
    // The drainboard empties left, over the basin edge at local Z=-0.26. Grooves lie on the surveyed steel.
    for(const x of [-0.052,0,0.052])sheet(this.channels,0.004,0.0009,0.24,v(x,0.0005,-0.175),rubber);
    this.strainer=new Mesh(new CylinderGeometry(0.035,0.031,0.006,18),steel);
    this.strainer.name="basin strainer";this.strainer.position.set(0.16,-0.310,-0.58);this.channels.add(this.strainer);
    for(let i=0;i<6;i++)sheet(this.channels,0.003,0.001,0.032,v(0.16+(i-2.5)*0.007,-0.3065,-0.58),rubber);
    const stream=(r:number)=>{const m=new Mesh(new CylinderGeometry(r,r,1,6),water);this.spray.add(m);return m;};
    for(let i=0;i<7;i++){
      const a=2*Math.PI*i/6;
      this.jets.push({water:stream(0.0018),offset:i===6?v(0,0,0):v(0.048*Math.cos(a),0,0.063*Math.sin(a))});
    }
    // The runoff first crosses the drainboard channel, then falls into the existing basin and drains.
    this.runoff=stream(0.0035);
    connect(stream(0.005),v(0,0.002,-0.277),v(0,-0.302,-0.297));
    connect(stream(0.0035),v(0,-0.302,-0.297),v(0.16,-0.306,-0.58));
    this.spray.visible=false;
  }
  update(open:boolean,tray:Object3D){
    this.trigger.rotation.z=open?-0.15:0;
    this.spray.visible=open;if(!open)return;
    const surface=this.spray.worldToLocal(tray.localToWorld(this.endpoint.set(0,0.059,0)));
    for(const jet of this.jets){
      const end=surface.clone().add(jet.offset),start=this.head.position.clone().addScaledVector(jet.offset,0.26);
      start.y-=0.017;connect(jet.water,start,end);
    }
    const outlet=tray.getObjectByName("produce drain")!;
    const start=this.spray.worldToLocal(outlet.getWorldPosition(this.endpoint));
    connect(this.runoff,start,v(0,0.002,-0.277));
  }
}
