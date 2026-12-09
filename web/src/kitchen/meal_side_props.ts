import {
  Box3, BufferGeometry, Color, CubicBezierCurve3, CurvePath, CylinderGeometry, Float32BufferAttribute, Group, IcosahedronGeometry, LineCurve3,
  InstancedMesh, LatheGeometry, Matrix4, Mesh, MeshStandardMaterial, Object3D, Quaternion, TubeGeometry, Vector2, Vector3,
} from "three";
import { ConvexHull } from "three/addons/math/ConvexHull.js";
import { lemonBroccoliRecipe, type BroccoliCargo } from "./meal_side";
import type { SolidShape, Vec3 } from "./spatial_contacts";

const steel = new MeshStandardMaterial({color:0xb7c4c7, metalness:0.77, roughness:0.32});
const coldSteel = new MeshStandardMaterial({color:0x99b6c2, metalness:0.64, roughness:0.48});
const bowlGlaze = new MeshStandardMaterial({color:0xf2e9d6, metalness:0, roughness:0.28});
const yellow = new MeshStandardMaterial({color:0xf1bb25, roughness:0.68});
const wax = new MeshStandardMaterial({color:0xd4aa42, roughness:0.45});
const juice = new MeshStandardMaterial({color:0xe2bc57, roughness:0.25});
const spread = new MeshStandardMaterial({color:0xf3df8b, roughness:0.42});
const greens = new MeshStandardMaterial({color:0xffffff, roughness:0.81});
const stemGeometry = new CylinderGeometry(0.82,1,1,6);
const crownGeometry = new IcosahedronGeometry(1,1), budGeometry = new IcosahedronGeometry(1,0);
const vertical = new Vector3(0,1,0);

function lathe(profile: readonly (readonly [number,number])[], segments = 32) {
  return new LatheGeometry(profile.map(([r,y])=>new Vector2(r,y)),segments);
}

/** A drawn steel pan with tapered sides, an interior and a returned flange around its rounded opening. */
function pan(width: number, length: number, height: number, pierced=false) {
  const verts: number[] = [], faces: number[] = [];
  const levels = [[0.026,0], [0.021,0.005], [0.006,height-0.006], [0,height-0.004],
    [0,height], [0.010,height], [0.025,0.007], [0.029,0.004]];
  const cornerSteps = 5, ringSize = 4*(cornerSteps+1);
  for (const [inset,y] of levels as [number,number][]) {
    const x=width/2-inset, z=length/2-inset, r=0.020;
    for (let c=0;c<4;c++) {
      const cx=(c===0 || c===3 ? 1 : -1)*(x-r), cz=(c<2 ? 1 : -1)*(z-r);
      for (let i=0;i<=cornerSteps;i++) {
        const a=(c+i/cornerSteps)*Math.PI/2;
        verts.push(cx+r*Math.cos(a),y,cz+r*Math.sin(a));
      }
    }
  }
  for (let n=0;n<levels.length-1;n++) for (let i=0;i<ringSize;i++) {
    const a=n*ringSize+i, b=n*ringSize+(i+1)%ringSize;
    faces.push(a,a+ringSize,b, b,a+ringSize,b+ringSize);
  }
  const perforations:Vector3[]=[];
  const last=(levels.length-1)*ringSize;
  if(!pierced){
    const base=verts.length/3;verts.push(0,0,0,0,0.004,0);
    for(let i=0;i<ringSize;i++)faces.push(base,i,(i+1)%ringSize,base+1,last+(i+1)%ringSize,last+i);
  }else perforatedBottom(verts,faces,perforations,width,length,last);
  const geo=new BufferGeometry();
  geo.setAttribute("position",new Float32BufferAttribute(verts,3)); geo.setIndex(faces); geo.computeVertexNormals();
  geo.userData.perforations=perforations;
  return geo;
}

/** A watertight 8 × 10 die pattern. Every hole and its sidewall are actual steel edges.
 * Nominal pan dimensions come from the recipe; the 5/32-inch drill follows Vollrath 90053. */
function perforatedBottom(verts:number[],faces:number[],holes:Vector3[],width:number,length:number,last:number){
  const nx=8,nz=10,ax=width/2-0.056,az=length/2-0.056,r=lemonBroccoliRecipe.perforationM/2;
  const grid=new Map<string,number>();
  const vert=(x:number,z:number)=>{const i=verts.length/3;verts.push(x,0,z,x,0.004,z);return i;};
  const at=(i:number,j:number)=>{
    const key=i+"/"+j;let n=grid.get(key);
    if(n===undefined){n=vert(ax*(i/nx-1),az*(j/nz-1));grid.set(key,n);}
    return n;
  };
  // Grid points carry both faces; the upper member of each pair has the next sequential index.
  const flat=(upper:number,a:number,b:number,c:number)=>{
    const x=(k:number)=>verts[3*k]!,z=(k:number)=>verts[3*k+2]!;
    const turn=(x(b)-x(a))*(z(c)-z(a))-(z(b)-z(a))*(x(c)-x(a));
    if((turn<0)===Boolean(upper))faces.push(a,b,c);else faces.push(a,c,b);
  };
  const around=[[2,1],[2,2],[1,2],[0,2],[0,1],[0,0],[1,0],[2,0]];
  for(let i=0;i<nx;i++)for(let j=0;j<nz;j++){
    const x=ax*((2*i+1)/nx-1),z=az*((2*j+1)/nz-1);holes.push(new Vector3(x,0,z));
    const outer=around.map(([u,v])=>at(2*i+u!,2*j+v!));
    const inner=around.map((_,n)=>vert(x+r*Math.cos(n*Math.PI/4),z+r*Math.sin(n*Math.PI/4)));
    for(let n=0;n<8;n++){
      const k=(n+1)%8,a=inner[n]!,b=inner[k]!;
      for(const t of [0,1]){
        flat(t,outer[n]!+t,outer[k]!+t,b+t);flat(t,outer[n]!+t,b+t,a+t);
      }
      faces.push(a,a+1,b+1,a,b+1,b);
    }
  }
  const outerCorners=[[2*nx,2*nz],[0,2*nz],[0,0],[2*nx,0]];
  for(const t of [0,1])for(let side=0;side<4;side++){
    const corner=outerCorners[side]!,next=outerCorners[(side+1)%4]!,gridCorner=at(corner[0]!,corner[1]!)+t;
    const first=side*6+t*last,edge=first+5,other=((side+1)%4)*6+t*last;
    for(let j=0;j<5;j++)flat(t,first+j,first+j+1,gridCorner);
    const count=Math.max(Math.abs(next[0]!-corner[0]!),Math.abs(next[1]!-corner[1]!));
    let prior=gridCorner;
    for(let j=1;j<=count;j++){
      const inner=at(Math.round(corner[0]!+(next[0]!-corner[0]!)*j/count),Math.round(corner[1]!+(next[1]!-corner[1]!)*j/count))+t;
      flat(t,edge,prior,inner);prior=inner;
    }
    flat(t,edge,prior,other);
  }
}

const fullPan = pan(lemonBroccoliRecipe.panSizeM[0],lemonBroccoliRecipe.panSizeM[1],lemonBroccoliRecipe.panSizeM[2],true);
const caddy = pan(0.19,0.25,0.030);
const servingBowl = lathe([[0,0],[0.043,0],[0.049,0.004],[0.066,0.012],[0.085,0.027],
  [0.101,0.049],[0.103,0.055],[0.101,0.058],[0.097,0.057],[0.081,0.033],[0.06,0.018],[0.041,0.008],[0,0.008]]);
const ramekin = lathe([[0,0],[0.028,0],[0.034,0.003],[0.037,0.039],[0.038,0.042],[0.035,0.043],
  [0.034,0.038],[0.030,0.003],[0,0.003]]);
// One US half cup in each tapered insert. The published recipe asks for equal volumes of juice and margarine.
const liquidHeight = 3 * 0.00011829411825 / (Math.PI * (0.034**2 + 0.034*0.030 + 0.030**2));
const liquid = new CylinderGeometry(0.034,0.030,liquidHeight,32);
const cupLid = new CylinderGeometry(0.038,0.038,0.005,24);
const lemon = lathe([[0,-0.047],[0.006,-0.045],[0.009,-0.039],[0.019,-0.032],[0.026,-0.022],
  [0.030,-0.010],[0.031,0.004],[0.030,0.015],[0.026,0.026],[0.017,0.035],[0.007,0.040],[0.003,0.044],[0,0.044]]);

function mesh(node: Group, geom: BufferGeometry, mat: MeshStandardMaterial, x=0,y=0,z=0) {
  const m=new Mesh(geom,mat);
  m.position.set(x,y,z); m.castShadow=true; m.receiveShadow=true; node.add(m);
  return m;
}

function handle(width: number, y: number) {
  const point=(x:number,z:number)=>new Vector3(x-width/2,y,z);
  const a=point(-0.022,-0.028),b=point(-0.022,0.028),path=new CurvePath<Vector3>();
  path.add(new CubicBezierCurve3(point(0.008,-0.046),point(-0.010,-0.046),point(-0.022,-0.040),a));
  path.add(new LineCurve3(a,b));
  path.add(new CubicBezierCurve3(b,point(-0.022,0.040),point(-0.010,0.046),point(0.008,0.046)));
  return path;
}
const panBar=handle(lemonBroccoliRecipe.panSizeM[0],0.040), caddyBar=handle(0.19,0.025);
const panHandle=new TubeGeometry(panBar,20,0.012,8,false), caddyHandle=new TubeGeometry(caddyBar,20,0.012,8,false);

const toKitchen=(v:Vector3):Vec3=>[v.x,-v.z,v.y];
const hullDirections: Vector3[] = [vertical,vertical.clone().negate()];
for(let n=0;n<12;n++) {
  const a=n*Math.PI/6;
  for(const height of [-1,-0.001,0.001,1]) hullDirections.push(new Vector3(Math.cos(a),height,Math.sin(a)));
}
/** A filled, rigid container has one outer convex contact envelope. The two caddy compartments and the real D-bar
 * stay separate so tools can reach the handle and pass through the space between the lemons or ramekins. */
function convexContact(mesh:Mesh):SolidShape {
  mesh.updateMatrix();
  const positions=mesh.geometry.getAttribute("position"), v=new Vector3(), vertices:Vector3[]=[];
  for(let i=0;i<positions.count;i++) vertices.push(v.fromBufferAttribute(positions,i).applyMatrix4(mesh.matrix).clone());
  const supports=new Set<Vector3>();
  for(const direction of hullDirections) {
    let best=vertices[0]!, dot=-Infinity;
    for(const point of vertices) {
      const projection=point.dot(direction);
      if(projection>dot){dot=projection;best=point;}
    }
    supports.add(best);
  }
  return {kind:"hull",points:[...supports].map(toKitchen)};
}

function barContacts(path:CurvePath<Vector3>,segments=8):SolidShape[] {
  // Both straight half-shafts meet at the grasp frame, so the soft pads can contact
  // their full width. The curved returns remain independent hard solids.
  return path.curves.flatMap(curve=>{
    const points=curve.getSpacedPoints(curve instanceof LineCurve3?2:(segments-2)/2).map(toKitchen);
    return points.slice(1).map((b,i)=>({kind:"capsule" as const,a:points[i]!,b,r:0.012}));
  });
}

/** The bottom and four convex rolled wall sectors share the exact vertices of the open full-size pan. */
function openPanContacts(geo:BufferGeometry):SolidShape[] {
  const vertices=geo.getAttribute("position");
  const at=(level:number,i:number)=>toKitchen(new Vector3().fromBufferAttribute(vertices,level*24+i%24));
  const floor:Vec3[]=[];
  for(let i=0;i<24;i++)floor.push(at(0,i),at(7,i));
  const result:SolidShape[]=[{kind:"hull",points:floor}];
  for(let side=0;side<4;side++){
    const points:Vec3[]=[];
    for(let i=0;i<=6;i++)for(let level=0;level<8;level++)points.push(at(level,3+side*6+i));
    result.push({kind:"hull",points});
  }
  return result;
}

function vessel(full: boolean, frosted: boolean) {
  const out=new Group(), width=full?lemonBroccoliRecipe.panSizeM[0]:0.19;
  const shell=mesh(out,full?fullPan:caddy,frosted?coldSteel.clone():steel);
  shell.name=full?"hotel-pan":"ingredient-caddy";
  mesh(out,full?panHandle:caddyHandle,steel).name="handling-bar";
  out.userData.contactShapes=full&&!frosted ? [...openPanContacts(fullPan),...barContacts(panBar,6)] :
    [convexContact(shell),...barContacts(full?panBar:caddyBar)];
  // Centre of the near 24 mm bar. The workcell can bind its grip to the same physical bar for every side parcel.
  const grip=new Object3D();
  grip.name="meal_grip"; grip.position.set(-width/2-0.022,full?0.040:0.025,0); out.add(grip);
  return out;
}

type Instances = { transforms: Matrix4[]; colors: Color[] };
type Floret={index:number;lower:boolean;peak:Vector3};
function floretBed(bowl: boolean, frozen: boolean,spoon=0) {
  const out=new Group(), stem:Instances={transforms:[],colors:[]}, lowerCrowns:Instances={transforms:[],colors:[]};
  const serving:Floret[]=[],point=new Vector3();
  const crown:Instances={transforms:[],colors:[]}, buds:Instances={transforms:[],colors:[]};
  // Raw and cooked views are the same load of 105 florets in the same individual poses.
  let seed=4519;
  const random=()=>{ seed=(Math.imul(seed,1664525)+1013904223)>>>0; return seed/4294967296; };
  const quat=new Quaternion(), scale=new Vector3();
  function store(batch:Instances, at:Vector3, size:Vector3, color:Color, q=new Quaternion()) {
    batch.transforms.push(new Matrix4().compose(at,q,size)); batch.colors.push(color);
  }
  function limb(a:Vector3,b:Vector3,r:number) {
    const delta=b.clone().sub(a), len=delta.length();
    quat.setFromUnitVectors(vertical,delta.divideScalar(len));
    store(stem,a.clone().lerp(b,0.5),scale.set(r,len,r),new Color(frozen?0xa7c995:0x8ebe64).multiplyScalar(0.84+0.2*random()),quat);
  }
  // The packed lower layer carries the top layer. Its mostly hidden crowns need fewer facets.
  const lowerCount=spoon?0:bowl?9:60, count=spoon||lowerCount+(bowl?12:45);
  const turn=new Matrix4(),axis=new Vector3(),shift=new Vector3(),extent=new Box3(),pieceBounds=new Box3();
  for(let i=0;i<count;i++) {
    const lower=i<lowerCount, index=lower?i:i-lowerCount, columns=lower?6:5, rows=lower?10:9;
    const radius=spoon?0.023:lower?0.054:0.072, theta=index*2.39996+(lower?1.2:0);
    const radial=bowl?radius*Math.sqrt((index+0.4)/(lower?lowerCount:count-lowerCount)):0;
    const x=bowl?radial*Math.cos(theta):(index%columns-(columns-1)/2)*0.044+(random()-0.5)*0.012;
    const z=bowl?radial*Math.sin(theta):(Math.floor(index/columns)-(rows-1)/2)*0.046+(random()-0.5)*0.012;
    const y=spoon?0.002:bowl?(lower?0.017:0.040)+0.010*(1-radial/radius):(lower?0.005:0.027)+0.004*random();
    const size=0.80+0.32*random(), base=new Vector3(x,y,z);
    const skin=lower?lowerCrowns:crown, first=[stem.transforms.length,skin.transforms.length,buds.transforms.length];
    const top=base.clone().add(new Vector3((random()-0.5)*0.012,0.018*size,(random()-0.5)*0.012));
    limb(base,top,0.0055*size);
    const start=random()*Math.PI*2;
    for(let b=0;b<4;b++) {
      const a=start+b*Math.PI/2+(random()-0.5)*0.32;
      const tip=top.clone().add(new Vector3(0.011*size*Math.cos(a), (0.009+random()*0.007)*size,0.011*size*Math.sin(a)));
      limb(top,tip,0.0035*size);
      const r=(0.012+random()*0.004)*size;
      const green=new Color(frozen?0x74a773:0x42753b).multiplyScalar(0.84+0.27*random());
      store(lower?lowerCrowns:crown,tip,scale.set(r,r*0.8,r),green);
      if(lower)continue;
      for(let n=0;n<7;n++) {
        const t=n*2.39996+a, rise=(n+0.5)/7, spread=Math.sqrt(1-rise*rise);
        const bud=tip.clone().add(new Vector3(r*0.87*spread*Math.cos(t),r*0.72*rise,r*0.87*spread*Math.sin(t)));
        const s=r*(0.24+0.13*random());
        store(buds,bud,scale.set(s,s*0.9,s),new Color(frozen?0x9cbd97:0x5f8c48).multiplyScalar(0.77+0.33*random()));
      }
    }
    // Cut florets tumble onto the pan or bowl, exposing stalks among the crowns. Settle each rotated piece
    // on its layer rather than rotating stalks through the steel bottom.
    const azimuth=2*Math.PI*random(), tilt=i%4===0?1.45+0.50*random():random()*1.25;
    axis.set(Math.cos(azimuth),0,Math.sin(azimuth));turn.makeRotationAxis(axis,tilt);
    turn.setPosition(shift.copy(base).sub(base.clone().applyMatrix4(turn)));
    pieceBounds.makeEmpty();
    const pieces=[[stem,stemGeometry],[skin,lower?budGeometry:crownGeometry],[buds,budGeometry]] as const;
    for(const [n,[batch,geo]] of pieces.entries()){
      if(!geo.boundingBox)geo.computeBoundingBox();
      for(let j=first[n]!;j<batch.transforms.length;j++){
        const m=batch.transforms[j]!.premultiply(turn);
        pieceBounds.union(extent.copy(geo.boundingBox!).applyMatrix4(m));
      }
    }
    const xLimit=spoon?0.046:bowl?0.091:lower?0.129:0.140, zLimit=spoon?0.046:bowl?0.091:lower?0.225:0.238;
    shift.set(Math.max(0,-xLimit-pieceBounds.min.x)-Math.max(0,pieceBounds.max.x-xLimit),
      y-pieceBounds.min.y,Math.max(0,-zLimit-pieceBounds.min.z)-Math.max(0,pieceBounds.max.z-zLimit));
    const peak=new Vector3(0,-Infinity,0);
    for(const [n,[batch,geo]] of pieces.entries())for(let j=first[n]!;j<batch.transforms.length;j++){
      const a=batch.transforms[j]!.elements;a[12]!+=shift.x;a[13]!+=shift.y;a[14]!+=shift.z;
      if(!bowl&&!frozen){
        const positions=geo.getAttribute("position");
        for(let v=0;v<positions.count;v++){
          point.fromBufferAttribute(positions,v).applyMatrix4(batch.transforms[j]!);
          if(point.y>peak.y)peak.copy(point);
        }
      }
    }
    if(!bowl&&!frozen)serving.push({index:i,lower,peak});
  }
  if(serving.length){
    // Peel portions from exposed crowns in descending height. Prefixes of the four instance buffers then
    // show exactly the florets left behind, including the true tip where the next spoon can make contact.
    serving.sort((a,b)=>a.peak.y-b.peak.y||a.index-b.index);
    for(const [batch,stride,layer] of [[stem,5,"all"],[lowerCrowns,4,"lower"],[crown,4,"top"],[buds,28,"top"]] as const){
      const order=serving.filter(f=>layer==="all"||(layer==="lower")===f.lower);
      const starts=order.map(f=>(f.index-(layer==="top"?lowerCount:0))*stride);
      batch.transforms=starts.flatMap(s=>batch.transforms.slice(s,s+stride));
      batch.colors=starts.flatMap(s=>batch.colors.slice(s,s+stride));
    }
    out.name="serving florets";out.userData.florets=serving;
  }
  for(const [batch,geometry,name] of [[stem,stemGeometry,"stems"],[lowerCrowns,budGeometry,"lower-crowns"],
    [crown,crownGeometry,"crowns"],[buds,budGeometry,"buds"]] as const) {
    if(!batch.transforms.length)continue;
    const m=new InstancedMesh(geometry,greens,batch.transforms.length);
    m.name=name; m.castShadow=true; m.receiveShadow=true;
    batch.transforms.forEach((matrix,i)=>{m.setMatrixAt(i,matrix);m.setColorAt(i,batch.colors[i]!);});
    m.computeBoundingBox();m.computeBoundingSphere();out.add(m);
  }
  return out;
}

/** Root origin sits on the supporting counter; the near handling bar is named `meal_grip`. */
export function broccoliCargoMesh(id: BroccoliCargo): Group {
  const full=id==="broccoli-stock" || id==="side-pan";
  const out=vessel(full,id==="broccoli-stock");
  out.name=id;
  if(full){
    addFood(out,false,id==="broccoli-stock");
    if(id==="side-pan"){
      out.userData.fullFoodContact=out.userData.contactShapes.pop();
      out.userData.panShell=out.userData.contactShapes;
      setBroccoliPanPortions(out,25);
    }
  }
  else if(id==="side-lemons") {
    for(const side of [-1,1]) {
      const fruit=mesh(out,lemon,yellow,-0.020,0.036,side*0.054);
      fruit.rotation.set(0.20,side*0.24,side*1.25);
      fruit.name="whole-lemon";
      out.userData.contactShapes.push(convexContact(fruit));
    }
    const cup=mesh(out,ramekin,steel,0.031,0.005,0),lid=mesh(out,cupLid,wax,0.031,0.048,0);
    cup.name="margarine-cup";lid.name="cup-lid";
    out.userData.contactShapes.push(convexContact(cup),convexContact(lid));
  } else {
    for(const side of [-1,1]) {
      const cup=mesh(out,ramekin,steel,0.004,0.004,side*0.052);
      cup.name=side<0?"juice-ramekin":"margarine-ramekin";
      const fill=mesh(out,liquid,side<0?juice:spread,0.004,0.007+liquidHeight/2,side*0.052);
      fill.name=side<0?"lemon-juice":"liquid-margarine";
      out.userData.contactShapes.push(convexContact(cup));
    }
  }
  return out;
}

/** Thaw the original 105 instanced florets in their accepted poses as the measured ice melts. */
export function setBroccoliIceFraction(pan:Object3D,ice:number){
  const step=Math.max(0,Math.min(24,Math.round(24*ice)));
  if(pan.userData.iceStep===step)return;
  pan.userData.iceStep=step;
  const warm=1-step/24;
  const shell=pan.getObjectByName("hotel-pan");
  if(shell instanceof Mesh)shell.material.color.lerpColors(coldSteel.color,steel.color,warm);
  for(const [name,frozen,cooked] of [["stems",0xa7c995,0x8ebe64],["lower-crowns",0x74a773,0x42753b],
    ["crowns",0x74a773,0x42753b],["buds",0x9cbd97,0x5f8c48]] as const){
    const part=pan.getObjectByName(name);
    if(!(part instanceof InstancedMesh)||!part.instanceColor)continue;
    const colors=part.instanceColor.array,cold=(part.userData.frostedColors??=new Float32Array(colors)) as Float32Array;
    const a=new Color(frozen),b=new Color(cooked);
    const ratio=[b.r/a.r,b.g/a.g,b.b/a.b];
    for(let i=0;i<colors.length;i++)colors[i]=cold[i]!*(1+warm*(ratio[i%3]!-1));
    part.instanceColor.needsUpdate=true;
  }
}

let frozenBedHull: SolidShape | undefined;

/** Hull of every rendered vertex in the fixed, frozen 105-floret load. */
function packedFoodHull(food: Group): SolidShape {
  const vertices: Vector3[] = [], instance = new Matrix4();
  food.updateMatrix();
  for (const batch of food.children) {
    if (!(batch instanceof InstancedMesh)) continue;
    batch.updateMatrix();
    const batchToPan = new Matrix4().multiplyMatrices(food.matrix, batch.matrix);
    const position = batch.geometry.getAttribute("position"), unique = new Map<string, Vector3>();
    for (let i = 0; i < position.count; i++) {
      const point = new Vector3().fromBufferAttribute(position, i);
      unique.set(point.toArray().join("/"), point);
    }
    for (let i = 0; i < batch.count; i++) {
      batch.getMatrixAt(i, instance);
      instance.premultiply(batchToPan);
      for (const point of unique.values()) vertices.push(point.clone().applyMatrix4(instance));
    }
  }
  const surface = new Set<Vector3>();
  for (const {edge} of new ConvexHull().setFromPoints(vertices).faces) {
    surface.add(edge.vertex.point);
    surface.add(edge.next.vertex.point);
    surface.add(edge.prev.vertex.point);
  }
  return {kind: "hull", points: [...surface].map(toKitchen)};
}

function addFood(out:Group,bowl:boolean,frozen:boolean) {
  const food=floretBed(bowl,frozen);
  out.add(food);
  if (frozen) {
    out.userData.contactShapes.push(frozenBedHull ??= packedFoodHull(food));
    return;
  }
  // The packed, co-moving florets have a continuous bulk envelope. Individual crown buds are optical detail.
  const bounds=new Box3().setFromObject(food), centre=bounds.getCenter(new Vector3()), half=bounds.getSize(new Vector3()).multiplyScalar(0.5);
  const radius=0.009;
  const shape:SolidShape=bowl ? {kind:"ellipsoid",c:toKitchen(centre),half:[half.x,half.z,half.y]} :
    {kind:"box",c:toKitchen(centre),half:[half.x-radius,half.z-radius,half.y-radius],r:radius};
  out.userData.contactShapes.push(shape);
}

/** The bottom and a ring of tapered ceramic wall sectors leave the genuine bowl opening free for a ladle. */
export function bowlShellContacts(foot:number,rim:number,height:number):SolidShape[] {
  const shapes:SolidShape[]=[{kind:"cylinder",c:[0,0,0.003],halfHeight:0.003,rBottom:foot,rTop:foot}];
  const profiles=[[foot,0,rim*0.82,height*0.47],[rim*0.82,height*0.47,rim,height]];
  for(const [r0,z0,r1,z1] of profiles as [number,number,number,number][])for(let i=0;i<12;i++){
    const points:Vec3[]=[];
    for(const angle of [i*Math.PI/6,(i+1)*Math.PI/6])for(const [r,z] of [[r0,z0],[r1,z1]] as [number,number][])
      for(const thick of [0,0.004])points.push([(r-thick)*Math.cos(angle),(r-thick)*Math.sin(angle),z]);
    shapes.push({kind:"hull",points});
  }
  return shapes;
}

export function broccoliServingBowl(portions=5): Group {
  const out=new Group();out.name="lemon-broccoli-family-bowl";
  const ceramic=mesh(out,servingBowl,bowlGlaze);
  ceramic.name="ceramic-bowl";
  out.userData.contactShapes=bowlShellContacts(0.043,0.103,0.058);
  addFood(out,true,false);
  out.userData.fullFoodContact=(out.userData.contactShapes as SolidShape[]).pop();
  setBroccoliBowlPortions(out,portions);
  return out;
}

/** Fill from the lower layer first. All four instanced batches advance by whole branched florets. */
export function setBroccoliBowlPortions(bowl:Group,portions:number) {
  if(!Number.isInteger(portions)||portions<0||portions>5)throw new RangeError("Invalid broccoli bowl portion count");
  if(bowl.userData.portions===portions)return;
  const count=Math.round(21*portions/5),lower=Math.min(9,count),top=count-lower;
  floretCounts(bowl,lower,top);
  const shapes=bowlShellContacts(0.043,0.103,0.058);
  const bulk=bowl.userData.fullFoodContact as SolidShape;
  let rimHeight=0.058;
  if(portions>0&&bulk.kind==="ellipsoid"){
    const f=portions/5,h=bulk.half[2]*(0.45+0.55*f);
    shapes.push({...bulk,c:[bulk.c[0],bulk.c[1],bulk.c[2]-bulk.half[2]+h],half:[bulk.half[0]*Math.sqrt(f),bulk.half[1]*Math.sqrt(f),h]});
    rimHeight=Math.max(rimHeight,bulk.c[2]-bulk.half[2]+2*h);
    bowl.traverse(n=>{if(n instanceof InstancedMesh&&n.count){n.computeBoundingBox();rimHeight=Math.max(rimHeight,n.boundingBox!.max.y);}});
  }
  // At its gravity-pour angle the eight-ounce ladle extends about 60 mm below its socket.
  // Leave a small drop above the actual topped-up bowl throughout the wrist rotation.
  bowl.userData.pourHeight=rimHeight+0.079;
  bowl.userData.contactShapes=shapes;bowl.userData.portions=portions;
}

export function broccoliPourPoint(bowl:Object3D){return bowl.localToWorld(new Vector3(0,bowl.userData.pourHeight,0));}

function floretCounts(container:Object3D,lower:number,top:number){
  const counts:Record<string,number>={stems:(lower+top)*5,"lower-crowns":lower*4,crowns:top*4,buds:top*28};
  container.traverse(n=>{if(n instanceof InstancedMesh)n.count=counts[n.name]??n.count;});
}

/** As each portion leaves, keep the steel, its open interior, its actual bar, and the remaining florets. */
export function setBroccoliPanPortions(container:Object3D,portions:number){
  if(!Number.isInteger(portions)||portions<0||portions>25)throw new RangeError("Invalid pan portion count");
  if(container.userData.portions===portions)return;
  const order=container.getObjectByName("serving florets")!.userData.florets as Floret[];
  const count=Math.round(order.length*portions/25),lower=order.slice(0,count).filter(f=>f.lower).length,top=count-lower;
  floretCounts(container,lower,top);
  const scoop=count?order[count-1]!.peak.clone():new Vector3(0,0.004,0);
  const shapes=[...container.userData.panShell] as SolidShape[];
  if(count){
    // Bound only the still-visible instanced geometry in the pan's own frame.
    const box=new Box3();
    container.traverse(n=>{if(n instanceof InstancedMesh&&n.count){n.computeBoundingBox();box.union(n.boundingBox!);}});
    box.max.y=scoop.y;
    const c=box.getCenter(new Vector3()),half=box.getSize(new Vector3()).multiplyScalar(0.5);
    shapes.push({kind:"box",c:toKitchen(c),half:[half.x,half.z,half.y]});
  }
  container.userData.scoop=scoop;container.userData.contactShapes=shapes;container.userData.portions=portions;
}

/** Uppermost actual vertex of the exposed cooked floret. */
export function broccoliScoopPoint(container:Object3D){return container.localToWorld((container.userData.scoop as Vector3).clone());}

/** A portion in the published eight-ounce bowl. The full pan has 105 florets divided among 25 guests. */
export function broccoliSpoonful(count:4|5){return floretBed(true,false,count);}
