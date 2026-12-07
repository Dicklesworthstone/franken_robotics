import { expect, test } from "bun:test";
import { BoxGeometry, Group, Mesh, Object3D, Triangle, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { ColdStockDoor } from "./kitchen/cold_stock";
import { coldPickupStance, coldRoomWalls } from "./kitchen/cold_room_walls";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { broccoliCargoMesh } from "./kitchen/meal_side_props";
import { mealStations } from "./kitchen/meal_service";

const base="../static/kitchen/assets/commissary_catering_3200";
const scene=await Bun.file(new URL(base+".scene3d.v1.json",import.meta.url)).json();
const model=(await new GLTFLoader().parseAsync(await Bun.file(new URL(base+".glb",import.meta.url)).arrayBuffer(),"")).scene;
const stations=mealStations(scene.fixtures);

test("the selected Optimus stance fits its full body across the real cooler opening at the citrus bar", () => {
  const f = scene.fixtures.find((f: {fixture_id: string}) => f.fixture_id === stations.cooler.fixture);
  const walls = coldRoomWalls(f)!;
  const left = walls.find(w => w.id.endsWith("/left-jamb"))!, right = walls.find(w => w.id.endsWith("/right-jamb"))!;
  const body = ARCHETYPE_CATALOG.optimus!, old: [number, number] = [5.249, 2.4335];
  const width = body.hull_half_wid_m * Math.cos(.035) + body.hull_half_len_m * Math.sin(.035) + .008;
  const aligned = coldPickupStance(f, old, width)!;
  expect(old[0] - body.hull_half_len_m).toBeLessThan(left.max_m[0]);
  expect(old[1] - body.hull_half_wid_m).toBeLessThan(left.max_m[1]);
  expect(aligned[0]).toBeCloseTo(old[0], 7);
  expect(aligned[1] - left.max_m[1]).toBeCloseTo(width, 7);
  expect(right.min_m[1] - aligned[1]).toBeGreaterThan(width);
  expect(coldPickupStance(f, aligned, width)).toEqual(aligned);
  expect(coldPickupStance(f, old, (right.min_m[1] - left.max_m[1]) / 2 + .01)).toBeNull();
});

function installed(which:"freezer"|"cooler") {
  const dock=stations[which], f=scene.fixtures.find((s:{fixture_id:string})=>s.fixture_id===dock.fixture);
  const j=f.joints.find((j:{joint_id:string})=>j.joint_id==="cam_lift_door");
  const leaf=model.getObjectByName(j.node_name)!.clone(true);
  const room=model.getObjectByName(f.gltf_node)!.clone(false);
  room.add(leaf);
  const cargo=broccoliCargoMesh(which==="freezer"?"broccoli-stock":"side-lemons");
  cargo.position.set(dock.work[0],dock.work[2],-dock.work[1]);
  cargo.rotation.y=dock.yaw;
  return {cargo,leaf,room,door:new ColdStockDoor(f,leaf),f};
}
function distanceToLeaf(leaf:Object3D,point:Vector3) {
  const triangle=new Triangle(),nearest=new Vector3();
  let dist=Infinity;
  leaf.updateWorldMatrix(true,true);
  leaf.traverse(node=>{
    if(!(node instanceof Mesh))return;
    const idx=node.geometry.getIndex(),pos=node.geometry.getAttribute("position");
    const count=idx?.count??pos.count;
    for(let i=0;i<count;i+=3){
      const corners=[triangle.a,triangle.b,triangle.c];
      for(let n=0;n<3;n++)corners[n]!.fromBufferAttribute(pos,idx?idx.getX(i+n):i+n).applyMatrix4(node.matrixWorld);
      dist=Math.min(dist,triangle.closestPointToPoint(point,nearest).distanceTo(point));
    }
  });
  return dist;
}

test("both walk-in doors physically withhold stock behind the closed and partly swung installed leaves", () => {
  for(const which of ["freezer","cooler"] as const) {
    const {cargo,leaf,door}=installed(which);
    expect(door.canWithdraw(cargo)).toBe(false);
    leaf.rotation.y=-0.55;
    expect(door.canWithdraw(cargo)).toBe(false);
    leaf.rotation.y=-Math.PI/2;
    expect(door.canWithdraw(cargo)).toBe(true);
    leaf.rotation.y=-1.919862177;
    expect(door.canWithdraw(cargo)).toBe(true);
    leaf.rotation.y=0;
    expect(door.canWithdraw(cargo)).toBe(false);
  }
});

test("the authored handle follows the actual swinging and rising leaf, stays on its latch, and returns to the surveyed pose", () => {
  for(const which of ["freezer","cooler"] as const) {
    const {leaf,door,f,room}=installed(which);
    const original=leaf.position.clone();
    const handle=f.sockets.find((s:{socket_id:string})=>s.socket_id==="handle_pull").local_pos_m;
    const expected=room.localToWorld(new Vector3(handle[0],handle[2],-handle[1]));
    const rest=door.handleWorld(new Vector3());
    expect(rest.distanceTo(expected)).toBeLessThan(0.000002);
    for(const angle of [0,0.46,0.92,1.38,1.84]) {
      leaf.rotation.y=-angle;
      leaf.position.y=original.y+0.024*angle/Math.PI;
      const at=door.handleWorld(new Vector3());
      expect(distanceToLeaf(leaf,at)).toBeLessThan(0.006);
      expect(at.y-rest.y).toBeCloseTo(0.024*angle/Math.PI,6);
      if(angle>1.3)expect(at.distanceTo(rest)).toBeGreaterThan(1);
    }
    leaf.position.copy(original);leaf.rotation.y=0;
    expect(door.handleWorld(new Vector3()).distanceTo(rest)).toBeLessThan(1e-10);
  }
});

test("an open door cannot admit cargo through a jamb, sill or lintel, or collect from the outside of the room", () => {
  const {cargo,leaf,door,room}=installed("freezer");
  leaf.rotation.y=-Math.PI/2;
  function trial(near:Vector3,size:[number,number,number]) {
    const piece=new Mesh(new BoxGeometry(...size));
    room.add(piece);piece.position.copy(near);
    return door.canWithdraw(piece);
  }
  const near=room.worldToLocal(cargo.getWorldPosition(new Vector3()));
  expect(trial(near,[0.2,0.1,0.2])).toBe(true);
  expect(trial(near,[1.08,0.1,0.2])).toBe(false);
  expect(trial(near.clone().setY(0.12),[0.2,0.1,0.2])).toBe(false);
  expect(trial(near.clone().setY(2.07),[0.2,0.1,0.2])).toBe(false);
  expect(trial(near.clone().setZ(0.40),[0.2,0.1,0.2])).toBe(false);
  expect(door.canWithdraw(new Group())).toBe(false);
  expect(()=>door.canWithdraw(cargo,-0.001)).toThrow();
});
