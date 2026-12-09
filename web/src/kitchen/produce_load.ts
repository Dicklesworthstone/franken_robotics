import {BoxGeometry, CylinderGeometry, type Group, Mesh, type Object3D, SphereGeometry, Vector3} from "three";
import {minestroneIngredients} from "./meal_service";

const steelDensity = 7900, boardDensity = 950; // kg/m³, 304 stainless and food-grade high-density polyethylene
const panGaugeM = .0004, tubeWallM = .001;
const ingredients = ["onion", "carrot", "cabbage", "celery", "spinach", "zucchini"] as const;
type Ingredient = typeof ingredients[number];
type MassProperties = {kg: number; moment: Vector3};

function empty(): MassProperties { return {kg: 0, moment: new Vector3()}; }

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

function addPart(sum: MassProperties, mesh: Mesh, frame: Object3D, kg: number) {
  sum.kg += kg;
  sum.moment.addScaledVector(frame.worldToLocal(mesh.getWorldPosition(new Vector3())), kg);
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
    const ingredient = ingredients.find(key => node.name === key || node.name.startsWith(key+"-"));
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
    addPart(tare, node, carrier, kg);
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
    if (node.name === "cook bail" && node.geometry instanceof SphereGeometry) {
      const {volume, centroid} = solidVolume(node, carrier), kg = volume * steelDensity;
      tare.kg += kg;
      tare.moment.addScaledVector(centroid, kg);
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
    } else if (node.name === "chute guide" && node.geometry instanceof CylinderGeometry) {
      const {radiusTop, height} = node.geometry.parameters;
      addPart(chute, node, carrier, Math.PI * radiusTop ** 2 * height * steelDensity);
    }
  }
  return {tare, chute, rawCentre: food.moment.divideScalar(food.kg)};
}
