import {BoxGeometry, CylinderGeometry, type Group, Mesh, type Object3D, SphereGeometry, Vector3} from "three";
import {minestroneIngredients} from "./meal_service";

const steelDensity = 7900, boardDensity = 950; // kg/m³, 304 stainless and food-grade high-density polyethylene
const panGaugeM = .0004, tubeWallM = .001;
const ingredients = ["onion", "carrot", "cabbage", "celery", "spinach", "zucchini"] as const;
type Ingredient = typeof ingredients[number];
/** Match a raw object to the ingredient whose mass it carries on the tray. */
export function rawIngredient(node: Object3D): Ingredient | undefined {
  return node instanceof Mesh
    ? ingredients.find(key => node.name === key || node.name.startsWith(key + "-"))
    : undefined;
}
type MassProperties = {kg: number; moment: Vector3};
/** Symmetric 3x3 inertia tensor in tray-local kitchen axes [ixx, iyy, izz, ixy, ixz, iyz] (kg·m^2). */
export type SymInertia3 = [number, number, number, number, number, number];
export interface MassInertiaProperties extends MassProperties {
  /** Inertia tensor about the tray origin in tray-local kitchen axes [kg·m^2]. */
  inertiaOrigin: SymInertia3;
}

function empty(): MassInertiaProperties { return {kg: 0, moment: new Vector3(), inertiaOrigin: [0, 0, 0, 0, 0, 0]}; }

function addPointInertia(I: SymInertia3, threePos: Vector3, kg: number) {
  // Tray-local Three (x, y, z) -> tray-local kitchen (x, -z, y)
  const x = threePos.x, y = -threePos.z, z = threePos.y;
  I[0] += kg * (y * y + z * z);
  I[1] += kg * (x * x + z * z);
  I[2] += kg * (x * x + y * y);
  I[3] -= kg * x * y;
  I[4] -= kg * x * z;
  I[5] -= kg * y * z;
}

function addBoxInertia(I: SymInertia3, threePos: Vector3, wx: number, hy: number, dz: number, kg: number) {
  // Box local principal moments (Three width=wx along X, height=hy along kitchen Z, depth=dz along kitchen Y)
  I[0] += (kg / 12) * (dz * dz + hy * hy);
  I[1] += (kg / 12) * (wx * wx + hy * hy);
  I[2] += (kg / 12) * (wx * wx + dz * dz);
  addPointInertia(I, threePos, kg);
}

/** Shift an inertia tensor from the tray origin to the center of mass (kitchen axes) via parallel-axis theorem. */
export function shiftInertiaToCom(inertiaOrigin: readonly number[], comKitchen: readonly [number, number, number], kg: number): SymInertia3 {
  const [cx, cy, cz] = comKitchen;
  return [
    Math.max(1e-7, inertiaOrigin[0]! - kg * (cy * cy + cz * cz)),
    Math.max(1e-7, inertiaOrigin[1]! - kg * (cx * cx + cz * cz)),
    Math.max(1e-7, inertiaOrigin[2]! - kg * (cx * cx + cy * cy)),
    inertiaOrigin[3]! + kg * cx * cy,
    inertiaOrigin[4]! + kg * cx * cz,
    inertiaOrigin[5]! + kg * cy * cz,
  ];
}

/** Integral of the indexed, closed solid in its own mesh frame. Convexity is unnecessary. */
function solidVolume(mesh: Mesh, frame: Object3D) {
  const geometry = mesh.geometry;
  const positions = geometry.getAttribute("position"), index = geometry.getIndex();
  const end = index ? index.count : positions.count;
  const a = new Vector3(), b = new Vector3(), c = new Vector3(), cross = new Vector3(), centroid = new Vector3();
  let sixVolume = 0;
  for (let i = 0; i < end; i += 3) {
    a.fromBufferAttribute(positions, index ? index.getX(i) : i);
    b.fromBufferAttribute(positions, index ? index.getX(i+1) : i+1);
    c.fromBufferAttribute(positions, index ? index.getX(i+2) : i+2);
    const v = a.dot(cross.crossVectors(b, c));
    sixVolume += v;
    centroid.addScaledVector(a, v).addScaledVector(b, v).addScaledVector(c, v);
  }
  if (!Number.isFinite(sixVolume) || Math.abs(sixVolume) < 1e-12) throw new Error("Open or degenerate solid: " + mesh.name);
  centroid.divideScalar(4 * sixVolume);
  frame.worldToLocal(mesh.localToWorld(centroid));
  const volume = Math.abs(sixVolume / 6 * mesh.matrixWorld.determinant() / frame.matrixWorld.determinant());
  return {volume, centroid};
}

function addPart(sum: MassInertiaProperties, mesh: Mesh, frame: Object3D, kg: number, boxDims?: [number, number, number]) {
  const pos = frame.worldToLocal(mesh.getWorldPosition(new Vector3()));
  sum.kg += kg;
  sum.moment.addScaledVector(pos, kg);
  if (boxDims) addBoxInertia(sum.inertiaOrigin, pos, boxDims[0], boxDims[1], boxDims[2], kg);
  else addPointInertia(sum.inertiaOrigin, pos, kg);
}

/** Mass and first moments are in the tray frame. The sheet's contact envelope
 * includes its folded edge. The metal occupies one sheet, with its gauge chosen
 * against the 0.337 kg 325 × 176 × 40 mm Rieber GN 1/3 bare pan (item 84010129).
 * The welded supports use one-millimetre-wall stainless tube. The rounded
 * terminal on the cook's grip is solid stainless. */
export function produceMassProperties(carrier: Object3D, whole: Group, diced: Group) {
  const tare = empty(), chute = empty(), food = empty();
  const lots = new Map<Ingredient, ReturnType<typeof solidVolume>[]>();
  for (const node of whole.children) {
    if (!(node instanceof Mesh)) continue;
    const ingredient = rawIngredient(node);
    if (ingredient) {
      const samples = lots.get(ingredient) ?? [];
      samples.push(solidVolume(node, carrier));
      lots.set(ingredient, samples);
      continue;
    }
    if (!(node.geometry instanceof BoxGeometry)) throw new Error("Unweighed tray part: " + node.name);
    const {width, height, depth} = node.geometry.parameters;
    const dims = [width, height, depth].sort((a,b) => a-b);
    const kg = node.name === "prep-board-insert" ? width * height * depth * boardDensity :
      dims[1]! * dims[2]! * panGaugeM * steelDensity;
    addPart(tare, node, carrier, kg, [width, height, depth]);
  }
  for (const key of ingredients) {
    const samples = lots.get(key);
    if (!samples?.length) throw new Error("Missing solid for recipe ingredient: " + key);
    const volume = samples.reduce((total, part) => total + part.volume, 0);
    const kg = minestroneIngredients[`${key}Kg`];
    food.kg += kg;
    for (const part of samples) food.moment.addScaledVector(part.centroid, kg * part.volume / volume);
  }
  for (const node of carrier.children) {
    if (!(node instanceof Mesh)) continue;
    if ((node.name === "cook bail" || node.name === "rear cook grip" || node.name === "carry cook grip left") && node.geometry instanceof SphereGeometry) {
      const {volume, centroid} = solidVolume(node, carrier), kg = volume * steelDensity;
      tare.kg += kg;
      tare.moment.addScaledVector(centroid, kg);
      addPointInertia(tare.inertiaOrigin, centroid, kg);
      continue;
    }
    if (!(node.geometry instanceof CylinderGeometry)) throw new Error("Unweighed handle part: " + node.name);
    const {radiusTop, radiusBottom, height} = node.geometry.parameters;
    if (radiusTop !== radiusBottom || radiusTop <= tubeWallM) throw new Error("Unsupported handle tube: " + node.name);
    const area = Math.PI * tubeWallM * (2 * radiusTop - tubeWallM);
    addPart(tare, node, carrier, area * height * steelDensity);
  }
  for (const node of diced.children) {
    if (!(node instanceof Mesh)) continue;
    if (node.name === "diced vegetable pour chute") {
      const {volume, centroid} = solidVolume(node, carrier);
      const kg = volume * steelDensity;
      chute.kg += kg;
      chute.moment.addScaledVector(centroid, kg);
      addPointInertia(chute.inertiaOrigin, centroid, kg);
    } else if (node.name === "chute guide" && node.geometry instanceof CylinderGeometry) {
      const {radiusTop, height} = node.geometry.parameters;
      addPart(chute, node, carrier, Math.PI * radiusTop ** 2 * height * steelDensity);
    }
  }
  return {tare, chute, rawCentre: food.moment.divideScalar(food.kg)};
}
