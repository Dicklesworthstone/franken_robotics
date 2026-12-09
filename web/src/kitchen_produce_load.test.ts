import {expect, test} from "bun:test";
import {Box3, Group, InstancedMesh, Matrix4, Mesh, Vector3} from "three";
import {GLTFLoader} from "three/addons/loaders/GLTFLoader.js";
import {produceMassProperties} from "./kitchen/produce_load";
import {MealProps} from "./kitchen/meal_props";
import {KitchenMealService, mealStations, minestroneIngredients} from "./kitchen/meal_service";
import {measureKitchenLab} from "./kitchen/meal_thermal";
import {meshSolids, solidGap} from "./kitchen/spatial_contacts";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url);
const bytes = (file:string) => Bun.file(new URL(file, dir)).arrayBuffer();
const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json",dir)).json();
thermal.initSync({module:await bytes("thermal/fs_kitchen_engine_bg.wasm")});
const stations = mealStations(manifest.fixtures), loader = new GLTFLoader();
const lab = measureKitchenLab(thermal);
const ready = () => MealProps.load(stations, async id => (await loader.parseAsync(await bytes("meal/"+id+".glb"),"")).scene);

test("the twelve raw ingredients lie on the actual insert, clear of each other and both welded handles", async () => {
  const tray = (await ready()).cargo.get("produce")!;
  tray.position.set(0, 0, 0);
  tray.quaternion.identity();
  tray.updateWorldMatrix(true, true);
  const insert = tray.getObjectByName("prep-board-insert")!;
  const deck = new Box3().setFromObject(insert, true);
  const raw = insert.parent!;
  const food = raw.children.filter((item): item is Mesh => item instanceof Mesh &&
    Boolean(item.name) && item !== insert && item.name !== "produce pan bottom");
  const steel = [...raw.children, ...tray.children].filter((item): item is Mesh =>
    item instanceof Mesh && item !== insert && !food.includes(item));
  expect(food).toHaveLength(12);
  expect(steel.some(item => item === tray.getObjectByName("cook bail"))).toBe(true);
  expect(steel.filter(item => item.name === "welded robot yoke")).toHaveLength(4);
  for (const [i, ingredient] of food.entries()) {
    const bounds = new Box3().setFromObject(ingredient, true);
    expect(bounds.min.y).toBeCloseTo(deck.max.y, 8);
    expect(bounds.min.x).toBeGreaterThan(deck.min.x);
    expect(bounds.max.x).toBeLessThan(deck.max.x);
    expect(bounds.min.z).toBeGreaterThan(deck.min.z);
    expect(bounds.max.z).toBeLessThan(deck.max.z);
    for (const other of [...food.slice(i + 1), ...steel]) {
      for (const a of meshSolids(ingredient)) for (const b of meshSolids(other)) {
        expect(solidGap(a, null, b, null).gap).toBeGreaterThan(0);
      }
    }
  }
  const diced = tray.getObjectByName("diced vegetable pour chute")!.parent!;
  let pieces = 0;
  for (const group of diced.children) if (group instanceof InstancedMesh) {
    const transform = new Matrix4(), pos = group.geometry.getAttribute("position");
    for (let i = 0; i < group.count; i++) {
      group.getMatrixAt(i, transform);
      const bounds = new Box3();
      for (let j = 0; j < pos.count; j++)
        bounds.expandByPoint(new Vector3().fromBufferAttribute(pos, j).applyMatrix4(transform));
      expect(bounds.min.x).toBeGreaterThan(deck.min.x);
      expect(bounds.max.x).toBeLessThan(deck.max.x);
      expect(bounds.min.z).toBeGreaterThan(deck.min.z);
      expect(bounds.max.z).toBeLessThan(deck.max.z);
      pieces++;
    }
  }
  expect(pieces).toBe(96);
});

test("weigh the six chilled lots, steel, board and both welded bails in the live load frame", async () => {
  const props = await ready(), batch = new KitchenMealService(stations,lab,"hybrid","minestrone","storage");
  const tray = props.cargo.get("produce")!, groups = tray.children.filter(n => n instanceof Group);
  const raw = groups.find(n => n.getObjectByName("carrot-on-board"))!;
  const cut = groups.find(n => n.getObjectByName("diced vegetable pour chute"))!;
  const observed = produceMassProperties(tray,raw,cut), foodKg = batch.lots.produce.kg;
  // Independently swept triangle first moments, measured on the cold shelf.
  expect(observed.rawCentre.x).toBeCloseTo(.002180,5);
  expect(observed.rawCentre.y).toBeCloseTo(.047465,5);
  expect(observed.rawCentre.z).toBeCloseTo(.013496,5);
  // The removable board alone accounts for 15 mm of PE across the 159 × 307 mm insert.
  expect(observed.tare.kg).toBeGreaterThan(.159*.307*.015*950 + .30);
  batch.lots.produce.holder = "carrier";
  const witness = props.loadFor(batch,"carrier")!;
  const local = tray.worldToLocal(witness.centre.clone());
  expect(witness.kg).toBeCloseTo(observed.tare.kg+foodKg,9);
  expect(props.loadFor(batch,"other")).toBeNull();
  tray.position.set(1.3,.25,-4.6);
  tray.rotation.set(.4,-1.1,.8);
  const posed = props.loadFor(batch,"carrier")!;
  expect(posed.centre.distanceTo(tray.localToWorld(local.clone()))).toBeLessThan(1e-9);
  expect(posed.kg).toBe(witness.kg);
  // Moving one actual ingredient changes precisely its own first moment, also in a rotated world.
  const onion = raw.getObjectByName("onion")!;
  onion.position.x+=.032;
  const shifted = produceMassProperties(tray,raw,cut);
  expect(shifted.rawCentre.clone().sub(observed.rawCentre).distanceTo(
    new Vector3(.032*minestroneIngredients.onionKg/foodKg,0,0))).toBeLessThan(1e-9);
  const stalk=raw.getObjectByName("celery")!;
  raw.remove(stalk);
  expect(()=>produceMassProperties(tray,raw,cut)).toThrow("Missing solid for recipe ingredient: celery");
});

test("only diced vegetables still in the mounted tray contribute to the carrier load", async () => {
  const props=await ready(), batch=new KitchenMealService(stations,lab,"hybrid","minestrone","storage");
  const tray=props.cargo.get("produce")!, weight=minestroneIngredients;
  const trayKg=batch.lots.produce.kg, owner="carrier";
  batch.completed.add("knife");
  batch.lots.produce.holder=owner;
  props.update(batch);
  const full=props.loadFor(batch,owner)!;
  const fullMoment=tray.worldToLocal(full.centre.clone()).multiplyScalar(full.kg);
  const diced=tray.getObjectByName("diced vegetable pour chute")!.parent!;
  const groups=diced.children.filter(n=>n instanceof InstancedMesh);
  expect(groups.map(g=>g.count)).toEqual([24,24,24,24]);
  const groupKg=[weight.carrotKg,weight.zucchiniKg+weight.spinachKg,weight.celeryKg,weight.onionKg+weight.cabbageKg];
  const moment=new Vector3(), transform=new Matrix4();
  for(const [j,node] of groups.entries())for(let i=0;i<node.count;i++){
    node.getMatrixAt(i,transform);
    const point=tray.worldToLocal(node.localToWorld(new Vector3().setFromMatrixPosition(transform)));
    moment.addScaledVector(point,groupKg[j]!/node.count);
  }
  props.vegetablePour.stockEmpty();
  const empty=props.loadFor(batch,owner)!;
  expect(full.kg-empty.kg).toBeCloseTo(trayKg,9);
  const emptyMoment=tray.worldToLocal(empty.centre.clone()).multiplyScalar(empty.kg);
  expect(fullMoment.sub(emptyMoment).distanceTo(moment)).toBeLessThan(1e-8);
});
