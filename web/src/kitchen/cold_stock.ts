import { Box3, InstancedMesh, Matrix4, Mesh, Object3D, Quaternion, Triangle, Vector3 } from "three";

interface ColdRoomFixture {
  fixture_id: string;
  pose: { x_m: number; y_m: number; z_m: number; yaw_rad: number };
  joints: { joint_id: string; hinge_axis: string; pivot_local_m: number[] }[];
  sockets: { socket_id: string; local_pos_m: number[] }[];
  swept_volumes: { kind: string; clearance_required_m: number; aabb_world_m: { min_m: number[]; max_m: number[] } }[];
}
function threePoint(xyz: number[]) {
  if (xyz.length!==3 || !xyz.every(Number.isFinite)) throw new RangeError("Invalid cold-room point");
  return new Vector3(xyz[0],xyz[2],-xyz[1]!);
}

/** The same accepted door mesh that closes the room in the scene, with its original fixture's pull socket.
 * The stock envelope travels straight out from the receiving shelf. Other people and equipment are resolved
 * by the workcell's 3D contact solver during the actual carry. Coordinates returned here are Three world metres. */
export class ColdStockDoor {
  private readonly inverseRoom=new Matrix4();
  private readonly leafHandle:Vector3;
  private readonly jamb:Box3;
  private readonly portalZ:number;
  private readonly localTriangles:Triangle[]=[];
  private readonly extents=new WeakMap<Object3D,Box3>();
  private readonly transform=new Matrix4();
  private readonly path=new Box3();
  private readonly triangle=new Triangle();
  private readonly centre=new Vector3();

  constructor(fixture:ColdRoomFixture,private readonly leaf:Object3D) {
    const hinge=fixture.joints.find(j=>j.joint_id==="cam_lift_door" && j.hinge_axis==="z");
    const handle=fixture.sockets.find(s=>s.socket_id==="handle_pull");
    const stance=fixture.sockets.find(s=>s.socket_id==="stance_front");
    const sweep=fixture.swept_volumes.find(s=>s.kind==="door_swing");
    if(!hinge||!handle||!stance||!sweep)throw new Error("Missing cold-room door geometry for "+fixture.fixture_id);
    const pivot=threePoint(hinge.pivot_local_m);
    this.leafHandle=threePoint(handle.local_pos_m).sub(pivot);
    this.portalZ=pivot.z;
    const {pose}=fixture;
    this.inverseRoom.compose(new Vector3(pose.x_m,pose.z_m,-pose.y_m),
      new Quaternion().setFromAxisAngle(new Vector3(0,1,0),pose.yaw_rad),new Vector3(1,1,1)).invert();
    const x=threePoint(stance.local_pos_m).x, width=sweep.clearance_required_m;
    const low=threePoint(sweep.aabb_world_m.min_m).y-pose.z_m, high=threePoint(sweep.aabb_world_m.max_m).y-pose.z_m;
    if(!Number.isFinite(width)||width<=0||high<=low)throw new RangeError("Invalid walk-in aperture");
    this.jamb=new Box3(new Vector3(x-width/2,low,-Infinity),new Vector3(x+width/2,high,this.portalZ+width));
    leaf.updateWorldMatrix(true,true);
    const inverseLeaf=leaf.matrixWorld.clone().invert();
    leaf.traverse(node=>{
      if(!(node instanceof Mesh))return;
      const {geometry}=node,position=geometry.getAttribute("position"),index=geometry.getIndex();
      if(!position)return;
      this.transform.multiplyMatrices(inverseLeaf,node.matrixWorld);
      function vertex(i:number,m:Matrix4) {
        return new Vector3().fromBufferAttribute(position,index?index.getX(i):i).applyMatrix4(m);
      }
      const n=index?.count??position.count;
      for(let i=0;i<n;i+=3)this.localTriangles.push(
        new Triangle(vertex(i,this.transform),vertex(i+1,this.transform),vertex(i+2,this.transform)));
    });
    if(!this.localTriangles.length)throw new Error("Cold-room moving leaf has no physical surface");
  }

  handleWorld(out:Vector3) {
    return this.leaf.localToWorld(out.copy(this.leafHandle));
  }

  private extent(cargo:Object3D) {
    const cached=this.extents.get(cargo);
    if(cached)return cached;
    cargo.updateWorldMatrix(true,true);
    const inverse=cargo.matrixWorld.clone().invert(),bounds=new Box3(),child=new Box3();
    cargo.traverseVisible(node=>{
      if(!(node instanceof Mesh))return;
      if(node instanceof InstancedMesh) {
        if(node.boundingBox===null)node.computeBoundingBox();
        if(node.boundingBox)child.copy(node.boundingBox);else return;
      } else {
        if(node.geometry.boundingBox===null)node.geometry.computeBoundingBox();
        if(node.geometry.boundingBox)child.copy(node.geometry.boundingBox);else return;
      }
      bounds.union(child.applyMatrix4(this.transform.multiplyMatrices(inverse,node.matrixWorld)));
    });
    if(!bounds.isEmpty())this.extents.set(cargo,bounds);
    return bounds;
  }

  /** Includes both jambs, sill, lintel and the rotated leaf/latch triangles. A closed, stalled or partly
   * obstructing door withholds pickup. The 2 mm default allows handling clearance around the cargo. */
  canWithdraw(cargo:Object3D, clearanceM=0.002) {
    if(!Number.isFinite(clearanceM)||clearanceM<0)throw new RangeError("Invalid cargo clearance");
    const local=this.extent(cargo);
    if(local.isEmpty())return false;
    cargo.updateWorldMatrix(true,false);
    this.path.copy(local).applyMatrix4(this.transform.multiplyMatrices(this.inverseRoom,cargo.matrixWorld)).expandByScalar(clearanceM);
    const path=this.path, jamb=this.jamb;
    if(path.min.x<jamb.min.x || path.max.x>jamb.max.x || path.min.y<jamb.min.y || path.max.y>jamb.max.y ||
      path.getCenter(this.centre).z>=this.portalZ)return false;
    path.max.z=Math.max(path.max.z,jamb.max.z);
    this.leaf.updateWorldMatrix(true,false);
    this.transform.multiplyMatrices(this.inverseRoom,this.leaf.matrixWorld);
    for(const rest of this.localTriangles) {
      const t=this.triangle.copy(rest);
      t.a.applyMatrix4(this.transform);t.b.applyMatrix4(this.transform);t.c.applyMatrix4(this.transform);
      if(path.intersectsTriangle(t))return false;
    }
    return true;
  }
}
