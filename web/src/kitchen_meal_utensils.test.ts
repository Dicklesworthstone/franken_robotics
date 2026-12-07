import { expect, test } from "bun:test";
import { Box3, Group, Mesh, MeshPhysicalMaterial, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenStaffCrew, parseStaffManifest, type StaffGesture } from "./kitchen/kitchen_staff";
import { MealProps } from "./kitchen/meal_props";
import { mealStations } from "./kitchen/meal_service";
import { fitCookwareGrain, ladleLiquidSurface, MealUtensil, type MealUtensilKind } from "./kitchen/meal_utensils";
import { interpolatePose, solidGap, type RigidPose, type SolidShape, type Vec3 } from "./kitchen/spatial_contacts";

const assets=new URL("../static/kitchen/meal/",import.meta.url);
const manifest=parseStaffManifest(await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json",import.meta.url)).json());
const asThree=(v:Vec3)=>new Vector3(v[0],v[2],-v[1]);
const tools=async(kind:MealUtensilKind)=>MealUtensil.load(kind,async id=>{
  const bytes=await Bun.file(new URL(id+".glb",assets)).arrayBuffer();
  const sha=kind==="knife"?"c7a1354b0d819eb8b3a19e8a728d68acf326768d9bf9c0c022d8ff72b1c7dce2":
    "3c58d2177a6cbde0ab8a3fad45e45f04ca6d396e3164bc4a014aa82bf4ba68b6";
  expect(new Bun.CryptoHasher("sha256").update(bytes).digest("hex")).toBe(sha);
  return (await new GLTFLoader().parseAsync(bytes,"")).scene;
});
function chef(gesture:StaffGesture) {
  const crew=new KitchenStaffCrew(manifest);
  crew.dispatch({staff_id:"cook",seq:1,activity:"prep",gesture,preset:"p50",at:{x:0,y:0,yaw:0},goal:{x:0,y:0,yaw:0},
    work_point:{x:0.33,y:0,z:1}});
  for(let i=0;i<90;i++)crew.step(1/60);
  return crew;
}
function verifyVisibleContact(tool:MealUtensil,pose:RigidPose,expectedCount:number) {
  tool.applyPose(pose);
  const shapes=tool.mesh.userData.contactShapes as SolidShape[], pt=new Vector3();
  let faces=0,vertices=0,largestGap=0;
  tool.mesh.traverse(n=>{
    if(!(n instanceof Mesh))return;
    const index=n.geometry.getIndex(), attr=n.geometry.getAttribute("position"),count=index?.count??attr.count;
    faces+=count/3;
    const seen=new Set<number>();
    for(let i=0;i<count;i++){
      const v=index?index.getX(i):i;
      if(seen.has(v))continue;
      seen.add(v);vertices++;
      pt.fromBufferAttribute(attr,v).applyMatrix4(n.matrixWorld);
      const point:SolidShape={kind:"sphere",r:0,c:[pt.x,-pt.z,pt.y]};
      largestGap=Math.max(largestGap,Math.min(...shapes.map(s=>solidGap(s,pose,point,null).gap)));
    }
  });
  expect(faces).toBe(expectedCount);expect(vertices).toBeGreaterThan(50);
  expect(shapes.length).toBeGreaterThan(1);
  expect(largestGap).toBeLessThan(0.00001);
}

test("the original NSF cookware keeps its steel reflectance and every metal face has a usable brush direction", async () => {
  const ids = ["NSF-HOTEL-PAN-HALF-4IN","NSF-STOCKPOT-8QT","NSF-STOCKPOT-20QT","NSF-CHEF-KNIFE-8IN","NSF-LADLE-8OZ"];
  let steelParts = 0, otherMaterials = 0, metalFaces = 0;
  for (const id of ids) {
    const data = await Bun.file(new URL(id + ".glb", assets)).arrayBuffer();
    const root = (await new GLTFLoader().parseAsync(data, "")).scene;
    const meshes: Mesh[] = [];
    root.traverse(n => { if (n instanceof Mesh) meshes.push(n); });
    const source = meshes.map(n => ({geometry:n.geometry, material:n.material, index:n.geometry.index,
      p:n.geometry.getAttribute("position"), normals:n.geometry.getAttribute("normal"), uv:n.geometry.getAttribute("uv")}));
    fitCookwareGrain(root);
    for (const [i, mesh] of meshes.entries()) {
      const original = source[i]!, g = mesh.geometry, mat = mesh.material;
      const uv = g.getAttribute("uv");
      expect(g).toBe(original.geometry); expect(g.index).toBe(original.index); expect(mat).toBe(original.material);
      expect(g.getAttribute("position")).toBe(original.p); expect(g.getAttribute("normal")).toBe(original.normals);
      if (!(mat instanceof MeshPhysicalMaterial) || mat.name !== "brushed_ss304") {
        expect(uv).toBe(original.uv); otherMaterials++; continue;
      }
      steelParts++;
      expect(mat.metalness).toBeCloseTo(0.94,5); expect(mat.roughness).toBeCloseTo(0.28,5);
      expect(mat.anisotropy).toBeCloseTo(0.65,5); expect(uv.count).toBe(original.p.count);
      const v = (j: number) => new Vector3().fromBufferAttribute(original.p, j);
      const index = g.index!;
      for (let k=0;k<index.count;k+=3) {
        const a=index.getX(k), b=index.getX(k+1), c=index.getX(k+2);
        const cross = v(b).sub(v(a)).cross(v(c).sub(v(a))).length();
        if (cross < 1e-12) continue;
        const area = (uv.getX(b)-uv.getX(a))*(uv.getY(c)-uv.getY(a)) - (uv.getY(b)-uv.getY(a))*(uv.getX(c)-uv.getX(a));
        expect(Math.abs(area)/cross).toBeGreaterThan(id === "NSF-HOTEL-PAN-HALF-4IN" ? 0.99 : 1e-4);
        metalFaces++;
      }
      fitCookwareGrain(root);
      expect(g.getAttribute("uv")).toBe(uv);
    }
  }
  expect(steelParts).toBe(7); expect(otherMaterials).toBeGreaterThan(0); expect(metalFaces).toBeGreaterThan(1100);

  const room = await Bun.file(new URL("../assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const props = await MealProps.load(mealStations(room.fixtures), async id => {
    const bytes = await Bun.file(new URL(id + ".glb", assets)).arrayBuffer();
    return (await new GLTFLoader().parseAsync(bytes, "")).scene;
  });
  const fitted = new Set<string>();
  props.root.traverse(n => {
    if (!(n instanceof Mesh) || !(n.material instanceof MeshPhysicalMaterial) || n.material.name !== "brushed_ss304") return;
    expect(n.geometry.hasAttribute("uv") || n.geometry.hasAttribute("tangent"), n.name).toBe(true);
    fitted.add(n.name);
  });
  expect([...fitted].some(name => name.includes("hotel_pan"))).toBe(true);
  expect([...fitted].some(name => name.includes("stockpot"))).toBe(true);
  expect([...fitted].some(name => name.includes("ladle"))).toBe(true);
});

test("the catalog knife and hollow ladle rest on a rotated counter with their rendered metal inside the registered 3D solids", async()=>{
  const counter=new Vector3(2.3,1.0,-4.1);
  for(const kind of ["knife","ladle"] as const) {
    const utensil=await tools(kind), holder=new Group();
    holder.position.set(-1.4,0.2,1.8);holder.rotation.y=0.78;holder.add(utensil.mesh);
    const pose=utensil.parkedPose(counter,-1.01);verifyVisibleContact(utensil,pose,kind==="knife"?68:216);
    const bounds=new Box3().setFromObject(utensil.mesh,true);
    expect(bounds.min.y).toBeCloseTo(counter.y,7);
    const grip=utensil.socketWorld(kind==="knife"?"pinch_grip_R":"grip_R",new Vector3());
    expect(grip.distanceTo(asThree(pose.p))).toBeLessThan(1e-9);
    if(kind==="knife"){
      expect(bounds.max.y-bounds.min.y).toBeCloseTo(0.022,6);
      expect(utensil.socketWorld("grip_R",new Vector3()).distanceTo(grip)).toBeCloseTo(0.063,7);
    }else{
      expect(bounds.max.y-bounds.min.y).toBeCloseTo(0.072,6);
      const centre=utensil.socketWorld("pour_target",new Vector3());
      expect(centre.y-counter.y).toBeCloseTo(0.048,7);
      const hit=new Raycaster(centre.clone().add(new Vector3(0,0.10,0)),new Vector3(0,-1,0)).intersectObject(utensil.mesh,true)[0]!;
      expect(hit.object.name).toBe("pressed eight-ounce interior");
      expect(centre.y-hit.point.y).toBeCloseTo(0.046,6);
      expect(ladleLiquidSurface(0.000236588).y).toBeCloseTo(0,4);
      expect(ladleLiquidSurface(0.000118294).y).toBeLessThan(-0.015);
    }
  }
});

test("the accepted cook pinch rocks the CAD edge against the board while its heel lifts clear through repeated chops",async()=>{
  const knife=await tools("knife"),crew=chef("chop"),heights:number[]=[], heels:number[]=[];
  for(let i=0;i<100;i++){
    const frame=crew.step(1/60)[0]!,pose=knife.heldPose(frame,"chop",1);
    knife.applyPose(pose);
    expect(knife.socketWorld("pinch_grip_R",new Vector3()).distanceTo(asThree(frame.sockets.pinch_grip_R))).toBeLessThan(1e-10);
    expect(knife.socketWorld("blade_tip",new Vector3()).y).toBeCloseTo(1,8);
    heights.push(knife.socketWorld("blade_edge",new Vector3()).y);
    heels.push(knife.socketWorld("blade_heel",new Vector3()).y);
    const tip=knife.socketWorld("blade_tip",new Vector3()),heel=knife.socketWorld("blade_heel",new Vector3());
    expect(tip.distanceTo(heel)).toBeCloseTo(0.21775,8);
    expect(knife.pinchForWorkPoint(knife.socketWorld("blade_edge",new Vector3()),pose,new Vector3())
      .distanceTo(asThree(frame.sockets.pinch_grip_R))).toBeLessThan(1e-9);
  }
  expect(Math.max(...heights)-Math.min(...heights)).toBeGreaterThan(0.010);
  expect(Math.max(...heels)-Math.min(...heels)).toBeGreaterThan(0.020);
  expect(Math.min(...heels)).toBeGreaterThanOrEqual(1);
  const high=crew.frames()[0]!,unreachable=knife.heldPose(high,"chop",0);
  knife.applyPose(unreachable);
  expect(knife.socketWorld("blade_tip",new Vector3()).y).toBeGreaterThan(0.7);
});

test("an 18 mm solid can enter the ladle's measured serving cavity and is stopped by its real heel and wall",async()=>{
  const ladle=await tools("ladle"),surface=new Vector3(1.7,0.92,-3.4);
  const pose=ladle.parkedPose(surface,0.73);
  ladle.applyPose(pose);
  const rim=ladle.socketWorld("pour_target",new Vector3());
  const steel=ladle.mesh.userData.contactShapes as SolidShape[];
  const gap=(x:number,y:number,radius:number)=>{
    const pt=rim.clone().add(new Vector3(x,y,0).applyQuaternion(ladle.mesh.quaternion));
    return Math.min(...steel.map(s=>solidGap(s,pose,{kind:"sphere",c:[pt.x,-pt.z,pt.y],r:radius},null).gap));
  };
  for(let drop=0;drop<=0.033;drop+=0.001)expect(gap(0,-drop,0.009)).toBeGreaterThan(0.001);
  expect(gap(0,-0.039,0.009)).toBeLessThan(-0.001);
  expect(gap(0.0438,-0.022,0.002)).toBeLessThan(-0.001);
  expect(gap(0.055,-0.022,0.002)).toBeGreaterThan(0.006);
  expect(gap(0.030,-0.022,0.002)).toBeGreaterThan(0.007);
});

test("a ladle's physical rim follows a real scoop and rolls for dispensing, with consistent swept and accepted poses", async()=>{
  const ladle=await tools("ladle"),crew=chef("ladle"),heights:number[]=[],normals:number[]=[];
  for(let i=0;i<165;i++) {
    const f=crew.step(1/60)[0]!,p=ladle.heldPose(f,"scoop");
    ladle.applyPose(p);
    expect(ladle.socketWorld("grip_R",new Vector3()).distanceTo(asThree(f.sockets.pinch_grip_R))).toBeLessThan(1e-9);
    const rim=ladle.socketWorld("pour_target",new Vector3());
    heights.push(rim.y);
    const normal=new Vector3(0,1,0).transformDirection(ladle.mesh.matrixWorld);
    normals.push(normal.y);
    expect(rim.distanceTo(asThree(f.sockets.pinch_grip_R))).toBeCloseTo(Math.hypot(0.2259,0.014),7);
  }
  expect(Math.max(...heights)-Math.min(...heights)).toBeGreaterThan(0.055);
  expect(Math.min(...normals)).toBeGreaterThan(0.75);
  const f=crew.frames()[0]!;
  const rise=0.143,pitch=ladle.scoopPitchForRise(rise);
  const shallow=ladle.heldPose(f,"scoop",undefined,pitch);ladle.applyPose(shallow);
  const actualRise=asThree(f.sockets.pinch_grip_R).y-ladle.socketWorld("pour_target",new Vector3()).y;
  expect(actualRise).toBeGreaterThanOrEqual(rise-1e-7);
  expect(ladle.depthBelowRim(shallow)).toBeCloseTo(ladle.socketWorld("pour_target",new Vector3()).y-
    new Box3().setFromObject(ladle.mesh,true).min.y,8);
  expect(new Vector3(0,1,0).transformDirection(ladle.mesh.matrixWorld).y).toBeGreaterThan(0.76);
  expect(()=>ladle.scoopPitchForRise(NaN)).toThrow();
  ladle.applyPose(ladle.heldPose(f,"carry"));
  expect(new Vector3(0,1,0).transformDirection(ladle.mesh.matrixWorld).y).toBeGreaterThan(0.99);
  expect(ladle.socketWorld("pour_target",new Vector3()).y).toBeGreaterThan(asThree(f.sockets.pinch_grip_R).y+0.010);
  ladle.applyPose(ladle.heldPose(f,"pour"));
  expect(new Vector3(0,1,0).transformDirection(ladle.mesh.matrixWorld).y).toBeLessThan(0.63);
  const p=crew.propose(1/30)[0]!,motion=ladle.heldMotion(p,"scoop");
  expect(motion.from.p).toEqual(p.sockets_from.pinch_grip_R);
  expect(motion.to.p).toEqual(p.sockets_to.pinch_grip_R);
  for(const fraction of [0,0.37,1,0]){
    const accepted=interpolatePose(motion,fraction);
    const hand=asThree(p.sockets_from.pinch_grip_R).lerp(asThree(p.sockets_to.pinch_grip_R),fraction);
    verifyVisibleContact(ladle,accepted,216);
    expect(ladle.socketWorld("grip_R",new Vector3()).distanceTo(hand)).toBeLessThan(1e-9);
  }
  expect(()=>ladle.heldPose(f,"chop")).toThrow();
  expect(()=>ladle.socketWorld("blade_edge",new Vector3())).toThrow();
});
