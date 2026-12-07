import { BoxGeometry, CylinderGeometry, Mesh, Object3D, Vector3 } from "three";
import type { FloorPoint, MealDock } from "./meal_service";
import type { KitchenAabb } from "./lie_fleet";

/** Travel along the shelf normal until the entire carried pan can turn in front of the cabinet. */
export function loadedCabinetBackstep(stance: FloorPoint, facing: number, cabinet: KitchenAabb, turnRadiusM: number): number {
  const nx = Math.cos(facing), ny = Math.sin(facing);
  const lip = Math.min(cabinet.min_m[0] * nx, cabinet.max_m[0] * nx) +
    Math.min(cabinet.min_m[1] * ny, cabinet.max_m[1] * ny);
  // The workcell can accept the stance 55 mm short. The remaining clearance covers the 1.5 mm contact skin.
  return Math.max(0, stance[0] * nx + stance[1] * ny - lip + turnRadiusM + .058);
}

/** Back the whole cook beyond the arc of the actual leaf before it swings shut. */
export function clearCabinetDoor(door: Object3D, from: FloorPoint, facing: number, body: KitchenAabb): FloorPoint {
  door.updateWorldMatrix(true, true);
  const hinge = door.getWorldPosition(new Vector3()), vertex = new Vector3();
  let leafRadius = 0;
  door.traverseVisible(part => {
    if (!(part instanceof Mesh)) return;
    const positions = part.geometry.getAttribute("position");
    for (let i = 0; i < positions.count; i++) {
      vertex.fromBufferAttribute(positions, i).applyMatrix4(part.matrixWorld);
      leafRadius = Math.max(leafRadius, Math.hypot(vertex.x - hinge.x, vertex.z - hinge.z));
    }
  });
  const dx = Math.max(from[0] - body.min_m[0], body.max_m[0] - from[0]);
  const dy = Math.max(from[1] - body.min_m[1], body.max_m[1] - from[1]);
  // The release controller accepts the last 65 mm of a backstep. Leave the whole
  // body outside the sweep even at that point and through its subsequent turn.
  const radius = leafRadius + Math.hypot(dx, dy) + .067;
  const x = from[0] - hinge.x, y = from[1] + hinge.z;
  if (Math.hypot(x, y) >= radius) return [from[0], from[1]];
  const nx = -Math.cos(facing), ny = -Math.sin(facing);
  const across = x * ny - y * nx, along = x * nx + y * ny;
  const retreat = Math.sqrt(Math.max(0, radius * radius - across * across)) - along;
  return [from[0] + retreat * nx, from[1] + retreat * ny];
}

// A full-size steam pan is 305 x 508 mm. Universal holding cabinet slides use 6.4 mm wire
// on 38.1 mm adjustment increments (Metro C5, spec 13.93, pp. 2–3).
// https://www.webstaurantstore.com/documents/specsheets/metro_c5_3_series_undercounter_holding_-_proofing_cabinets.pdf
const radius = .0032, pitch = .0381;

/** Center the pan behind the donor's closing face. Its handle_pull is 620 mm from the
 * hinge-side outer wall of the 660 mm cabinet; the working dock faces that handle. */
export function warmerPanSeat(node: Object3D, dock: MealDock): void {
  const c = Math.cos(dock.yaw), s = Math.sin(dock.yaw);
  const [x, y, z] = dock.work, lateral = .620 - .660 / 2;
  node.position.set(x + .30 * c - lateral * s, z, -y - .30 * s - lateral * c);
  node.rotation.set(0, dock.yaw, 0);
}

/** Open the solid CAD preview behind FrankenSim's original 175-degree leaf; keep its casters,
 * handle, hinge, material and surveyed outside dimensions. The inserted steel is simulated equipment. */
export function fitBroccoliWarmer(model: Object3D): void {
  const cabinet = model.getObjectByName("fx_holding_cab_1");
  const donor = cabinet?.getObjectByName("asset_nsf_holding_cabinet_mesh");
  const door = cabinet?.getObjectByName("fx_holding_cab_1_door");
  if (!cabinet || !(donor instanceof Mesh) || !door || donor.userData.recessedHotCabinet) return;
  donor.geometry.computeBoundingBox();
  const { min, max } = donor.geometry.boundingBox!, wall = .0254, steel = donor.material;
  const front = -max.z, back = -min.z, width = max.x - min.x, centre = (min.x + max.x) / 2;
  function plate(name: string, x0: number, x1: number, y0: number, y1: number, d0: number, d1: number) {
    const mesh = new Mesh(new BoxGeometry(x1 - x0, y1 - y0, d1 - d0), steel);
    mesh.name = name;
    mesh.position.set((x0 + x1) / 2, (y0 + y1) / 2, -(d0 + d1) / 2);
    mesh.castShadow = mesh.receiveShadow = true;
    cabinet!.add(mesh);
  }
  // Replace only the solid beveled body primitive; other primitives belong to the donor's wheels and door.
  donor.geometry = new BoxGeometry(width, wall, back - front).translate(
    centre,
    min.y + wall / 2,
    -(back + front) / 2,
  );
  donor.userData.recessedHotCabinet = true;
  const bottom = min.y + wall, top = max.y - wall;
  plate("holding cabinet crown", min.x, max.x, top, max.y, front, back);
  plate("holding cabinet left insulated wall", min.x, min.x + wall, bottom, top, front + .008, back);
  plate("holding cabinet right insulated wall", max.x - wall, max.x, bottom, top, front + .008, back);
  plate("holding cabinet insulated back", min.x + wall, max.x - wall, bottom, top, back - wall, back);
  function wire(name: string, a: Vector3, b: Vector3) {
    const axis = b.clone().sub(a);
    const mesh = new Mesh(new CylinderGeometry(radius, radius, axis.length(), 12), steel);
    mesh.name = name;
    mesh.position.copy(a).lerp(b, .5);
    mesh.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), axis.normalize());
    mesh.castShadow = mesh.receiveShadow = true;
    cabinet!.add(mesh);
  }
  for (const slots of [-16, -8, 0, 8, 16]) {
    const y = door.position.y + slots * pitch - radius;
    for (const side of [-1, 1]) {
      // Two transverse steel arms anchor each fore-aft rail to the side wall.
      const x = centre + side * .211, wallX = centre + side * (width / 2 - wall);
      const a = new Vector3(x, y, -(front + .038)), b = new Vector3(x, y, -(back - wall - .040));
      wire("holding pan slide", a, b);
      for (const z of [a.z - .018, b.z + .018]) {
        wire("holding slide wall bracket", new Vector3(wallX, y, z), new Vector3(x, y, z));
      }
    }
  }
  cabinet.updateWorldMatrix(true, true);
}
