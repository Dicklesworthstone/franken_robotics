import { expect, test } from "bun:test";
import { Box3, Color, CylinderGeometry, Group, InstancedMesh, Matrix4, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { broccoliCargoMesh, broccoliPourPoint, broccoliScoopPoint, broccoliServingBowl, broccoliSpoonful,
  setBroccoliBowlPortions, setBroccoliPanPortions } from "./kitchen/meal_side_props";
import { lemonBroccoliRecipe, type BroccoliCargo } from "./kitchen/meal_side";
import { type SolidShape, SpatialContactWorld, vesselAgentDef } from "./kitchen/spatial_contacts";
import { GraspContacts } from "./kitchen/meal_grasp_contacts";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { ServiceContacts } from "./kitchen/meal_contacts";

const cargos: BroccoliCargo[] = ["broccoli-stock","side-lemons","side-dressing","side-pan"];
const up = new Vector3(0,1,0);

function meshAt(group:Group, name:string): Mesh {
  const found=group.getObjectByName(name);
  if(!(found instanceof Mesh))throw new Error("Missing mesh "+name);
  return found;
}
function instances(group:Group, name:string): InstancedMesh {
  const found=meshAt(group,name);
  if(!(found instanceof InstancedMesh))throw new Error("Missing instance batch "+name);
  return found;
}

test("the rounded stainless hotel pan has the recipe dimensions, a closed shell and an open interior", () => {
  const mesh=meshAt(broccoliCargoMesh("broccoli-stock"),"hotel-pan");
  const size=new Box3().setFromObject(mesh,true).getSize(new Vector3());
  const [width,length,height]=lemonBroccoliRecipe.panSizeM;
  expect(size.x).toBeCloseTo(width,6);expect(size.z).toBeCloseTo(length,6);expect(size.y).toBeCloseTo(height,6);
  const indices=mesh.geometry.index!, edges=new Map<string,number>();
  for(let i=0;i<indices.count;i+=3) {
    const tri=[indices.getX(i),indices.getX(i+1),indices.getX(i+2)];
    for(let j=0;j<3;j++) {
      const a=tri[j]!, b=tri[(j+1)%3]!, key=Math.min(a,b)+"/"+Math.max(a,b);
      edges.set(key,(edges.get(key)??0)+1);
    }
  }
  expect(new Set(edges.values())).toEqual(new Set([2]));
  const floor=new Raycaster(new Vector3(0.02,0.2,-0.04),up.clone().negate()).intersectObject(mesh);
  expect(floor[0]!.point.y).toBeCloseTo(0.004,6);
  const rolledRim=new Raycaster(new Vector3(width/2-0.004,0.2,0),up.clone().negate()).intersectObject(mesh);
  expect(rolledRim[0]!.point.y).toBeCloseTo(height,6);
});

test("every named grasp is centered on its rendered 24 mm D-bar and on the coincident collision capsules", () => {
  for(const id of cargos) {
    const cargo=broccoliCargoMesh(id);
    cargo.position.set(1.63,0.78,-2.4);cargo.rotation.y=1.20;
    cargo.updateMatrixWorld(true);
    const grip=cargo.getObjectByName("meal_grip")!,bar=meshAt(cargo,"handling-bar");
    const centre=grip.getWorldPosition(new Vector3());
    for(const sign of [-1,1]) {
      const hit=new Raycaster(centre.clone().addScaledVector(up,sign*0.06),up.clone().multiplyScalar(-sign)).intersectObject(bar);
      expect(hit.length).toBeGreaterThan(0);
      expect(hit[0]!.point.distanceTo(centre)).toBeCloseTo(0.012,5);
    }
    const shapes=cargo.userData.contactShapes as SolidShape[];
    expect(shapes.length).toBeLessThanOrEqual(13);
    const world=new SpatialContactWorld();
    world.registerAgent(vesselAgentDef(id,[0.3,0.3,0.1],shapes));
    const handles=new GraspContacts(world).measure(id,cargo);
    // The pads extend 15 mm either side of the commanded frame. Each can press the same
    // 24 mm steel shaft. Beyond the shaft, the bent returns still block the gripper.
    for(const side of [-0.015,0,0.015]) {
      const touches=world.solidsNear(id,[grip.position.x,side,grip.position.y],0);
      expect(touches.some(c=>handles.includes(c.shape)&&shapes[c.shape]?.kind==="capsule")).toBe(true);
      const axis=cargo.localToWorld(new Vector3(grip.position.x,grip.position.y,-side));
      const hit=new Raycaster(axis.clone().addScaledVector(up,0.06),up.clone().negate()).intersectObject(bar);
      expect(hit[0]!.point.distanceTo(axis)).toBeCloseTo(0.012,5);
    }
    const mountingEnd=world.solidsNear(id,[grip.position.x+0.030,0.046,grip.position.y],0);
    expect(mountingEnd.length).toBeGreaterThan(0);
    expect(mountingEnd.every(c=>!handles.includes(c.shape))).toBe(true);
    for(const s of shapes) {
      const below=s.kind==="hull"?Math.min(...s.points.map(p=>p[2])):s.kind==="box"?s.c[2]-s.half[2]-(s.r??0):
        s.kind==="capsule"?Math.min(s.a[2],s.b[2])-s.r:0;
      expect(below).toBeGreaterThanOrEqual(0);
    }
  }
});

test("the frozen pan remains clamped to the actual jaw through uphill and downhill chassis pitch", () => {
  const fleet = new CommissaryFleetController(undefined, "service"), cad = new KitchenCadFleet();
  const id = "quad-arm-01", prop = "broccoli-stock";
  for (const r of fleet.robots.filter(r => r.id !== id)) fleet.removeRobot(r.id);
  let current = fleet.snapshot();
  const sync = (packet: typeof current) => {
    cad.sync(packet.robots, id, null, false);
    cad.group.updateMatrixWorld(true);
  };
  sync(current);
  const vis = cad.visuals.get(id)!;
  const target = vis.modelRoot.localToWorld(new Vector3(0.75, 0.48, 0));
  for (let i = 0; i < 90; i++) cad.setWorkTarget(id, target, 0.024, 1 / 30);
  expect(cad.workContactReached(id, target, 0.024)).toBe(true);
  const centre = new Vector3(), q = new Quaternion();
  expect(cad.readToolFrame(id, centre, q)).toBe(true);
  const pan = broccoliCargoMesh(prop), bar = pan.getObjectByName("meal_grip")!;
  pan.quaternion.copy(q);
  pan.position.copy(centre).sub(bar.position.clone().applyQuaternion(q));
  pan.updateMatrixWorld(true);
  const contacts = new ServiceContacts(new Group()), intent = new Map([[id, prop]]);
  const cargo = { id: prop, mesh: pan, holder: id };
  contacts.resolve(cad, current, current, [], sync, [cargo], intent, 1 / 30, []);
  const initialGap = new Quaternion().copy(q).invert().multiply(pan.quaternion);
  for (const pitch of [0.045, 0.085, 0.040, 0, -0.045, -0.085, -0.040, 0]) {
    const next = structuredClone(current);
    next.robots[0]!.pose_blender_m.pitch = pitch;
    const fraction = contacts.resolve(cad, current, next, [], sync, [cargo], intent, 1 / 30, []).get(id)!;
    expect(fraction).toBe(1);
    const held = contacts.last!.agents.get(id)!.carried[prop]!;
    pan.position.set(held.p[0], held.p[2], -held.p[1]);
    pan.quaternion.set(held.q[0], held.q[2], -held.q[1], held.q[3]);
    pan.updateMatrixWorld(true);
    expect(cad.readToolFrame(id, centre, q)).toBe(true);
    expect(centre.distanceTo(bar.getWorldPosition(new Vector3()))).toBeLessThan(1e-7);
    expect(q.clone().invert().multiply(pan.quaternion).angleTo(initialGap)).toBeLessThan(1e-7);
    expect(contacts.grasp.faults()).toHaveLength(0);
    current = next;
  }
  cad.sync([], "", null, false);
});

test("the caddy holds two actual lemons or two separately measured half cups of dressing", () => {
  const lemons=broccoliCargoMesh("side-lemons");
  const fruit=lemons.children.filter(o=>o.name==="whole-lemon");
  expect(fruit.length).toBe(lemonBroccoliRecipe.wholeLemons);
  for(const item of fruit)expect(new Box3().setFromObject(item,true).min.y).toBeCloseTo(0.004,3);
  expect(lemons.getObjectByName("cup-lid")).toBeDefined();
  const dressing=broccoliCargoMesh("side-dressing");
  for(const id of ["lemon-juice","liquid-margarine"]) {
    const liquid=meshAt(dressing,id).geometry as CylinderGeometry;
    const {radiusTop:a,radiusBottom:b,height:h}=liquid.parameters;
    expect(Math.PI*h*(a*a+a*b+b*b)/3).toBeCloseTo(0.00011829411825,11);
  }
  expect(meshAt(dressing,"lemon-juice").material).not.toBe(meshAt(dressing,"liquid-margarine").material);
});

test("an entire batch has five bowls' worth of posed florets, sensible draw cost and visibly distinct cold and cooked crowns", () => {
  const cold=broccoliCargoMesh("broccoli-stock"), hot=broccoliCargoMesh("side-pan"), bowl=broccoliServingBowl();
  expect(bowl.userData.portions).toBe(5);
  const crownCount=(g:Group)=>instances(g,"lower-crowns").count+instances(g,"crowns").count;
  expect(crownCount(hot)).toBe(crownCount(bowl)*5);
  expect(instances(hot,"stems").count).toBe(instances(bowl,"stems").count*5);
  const cc=new Color(),hc=new Color();
  instances(cold,"crowns").getColorAt(0,cc);instances(hot,"crowns").getColorAt(0,hc);
  expect(cc.g).toBeGreaterThan(hc.g*1.4);
  for(const g of [cold,hot,bowl]) {
    let triangles=0,draws=0;
    g.traverse(n=>{
      if(!(n instanceof Mesh))return;
      draws++;
      const count=n instanceof InstancedMesh?n.count:1;
      triangles+=count*(n.geometry.index?.count??n.geometry.getAttribute("position").count)/3;
      if(n instanceof InstancedMesh) {
        const m=new Matrix4();let maxSpan=0;
        const pos=new Vector3();
        for(let i=0;i<n.count;i++) {
          n.getMatrixAt(i,m);expect(m.determinant()).toBeGreaterThan(0);
          maxSpan=Math.max(maxSpan,pos.setFromMatrixPosition(m).length());
        }
        expect(maxSpan).toBeLessThan(g===bowl?0.14:0.27);
      }
    });
    expect(draws).toBeLessThanOrEqual(6);
    expect(triangles).toBeLessThan(g===bowl?21_000:68_000);
    const rim=meshAt(g,g===bowl?"ceramic-bowl":"hotel-pan");
    expect(new Box3().setFromObject(instances(g,"crowns")).max.y).toBeGreaterThan(new Box3().setFromObject(rim).max.y);
  }
});

test("each half cup adds actual florets to the same ceramic bowl and eventually fills its cooked-food hull",()=>{
  const bowl=broccoliServingBowl(0),ceramic=meshAt(bowl,"ceramic-bowl");
  const emptyShapes=(bowl.userData.contactShapes as SolidShape[]).length;
  let last=-1;
  for(let n=0;n<=5;n++){
    setBroccoliBowlPortions(bowl,n);
    const count=(instances(bowl,"lower-crowns").count+instances(bowl,"crowns").count)/4;
    expect(count).toBeGreaterThan(last);last=count;
    expect(meshAt(bowl,"ceramic-bowl")).toBe(ceramic);
    expect(bowl.userData.contactShapes).toHaveLength(emptyShapes+(n>0?1:0));
  }
  expect(last).toBe(21);
  setBroccoliBowlPortions(bowl,0);expect(instances(bowl,"crowns").count).toBe(0);
  expect(instances(bowl,"lower-crowns").count).toBe(0);
});

test("each scoop removes complete florets from the exposed surface and fits the actual ladle bowl",()=>{
  const pan=broccoliCargoMesh("side-pan");
  pan.position.set(2.5,0.95,-3.5);pan.rotation.y=1.1;pan.updateMatrixWorld(true);
  const bowls=[broccoliSpoonful(4),broccoliSpoonful(5)];
  let priorHeight=Infinity,total=0;
  for(let portions=25;portions>0;portions--){
    setBroccoliPanPortions(pan,portions);
    const count=Math.round(105*portions/25), removed=count-Math.round(105*(portions-1)/25);
    const spoon=bowls[removed-4]!;
    expect(instances(spoon,"stems").count).toBe(removed*5);
    expect(instances(spoon,"crowns").count).toBe(removed*4);
    expect(instances(spoon,"buds").count).toBe(removed*28);
    const extent=new Box3().setFromObject(spoon,true).getSize(new Vector3());
    expect(Math.max(extent.x,extent.z)).toBeLessThan(0.095);
    expect(instances(pan,"stems").count).toBe(count*5);
    const point=broccoliScoopPoint(pan);
    expect(point.y).toBeLessThan(priorHeight);priorHeight=point.y;
    if(portions===25||portions===12||portions===1){
      const peak=new Vector3(0,-Infinity,0),v=new Vector3(),m=new Matrix4();
      pan.traverse(n=>{
        if(!(n instanceof InstancedMesh))return;
        const vertices=n.geometry.getAttribute("position");
        for(let i=0;i<n.count;i++){
          n.getMatrixAt(i,m);m.premultiply(n.matrixWorld);
          for(let j=0;j<vertices.count;j++){
            v.fromBufferAttribute(vertices,j).applyMatrix4(m);
            if(v.y>peak.y)peak.copy(v);
          }
        }
      });
      expect(point.distanceTo(peak)).toBeLessThan(0.000001);
      const fill=(pan.userData.contactShapes as SolidShape[]).at(-1)!;
      expect(fill.kind).toBe("box");
      if(fill.kind==="box")expect(pan.position.y+fill.c[2]+fill.half[2]).toBeCloseTo(point.y,6);
    }
    total+=removed;
  }
  expect(total).toBe(105);
  setBroccoliPanPortions(pan,0);
  expect(pan.userData.contactShapes).toBeArrayOfSize(11);
  expect(instances(pan,"stems").count).toBe(0);
  const bowl=broccoliServingBowl(0),empty=broccoliPourPoint(bowl);
  setBroccoliBowlPortions(bowl,5);
  const full=broccoliPourPoint(bowl),visible=new Box3().setFromObject(bowl).max.y;
  expect(full.y).toBeGreaterThan(empty.y);
  expect(full.y-visible).toBeGreaterThanOrEqual(0.0789);
});
