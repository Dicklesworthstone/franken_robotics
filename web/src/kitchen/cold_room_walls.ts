import type { KitchenAabb, Vec3 } from "./lie_fleet";

interface ColdRoomFixture {
  fixture_id: string;
  archetype_id?: string;
  local_extents_m?: number[];
  pose?: { x_m: number; y_m: number; z_m: number; yaw_rad: number };
  joints?: { joint_id: string; pivot_local_m: number[] }[];
  sockets?: { socket_id: string; local_pos_m: number[] }[];
  swept_volumes?: { kind: string; clearance_required_m: number; aabb_world_m: { max_m: number[] } }[];
}

/** The nearest stance whose chassis clears both surveyed jambs, preserving the reach depth. */
export function coldPickupStance(f: ColdRoomFixture, point: [number, number], halfWidth: number): [number, number] | null {
  const stance = f.sockets?.find(s => s.socket_id === "stance_front"), sweep = f.swept_volumes?.find(s => s.kind === "door_swing");
  if (!stance || !sweep || !f.pose || !Number.isFinite(halfWidth) || halfWidth <= 0) return null;
  const room = sweep.clearance_required_m / 2 - halfWidth;
  if (!Number.isFinite(room) || room < 0) return null;
  const { x_m, y_m, yaw_rad } = f.pose, c = Math.cos(yaw_rad), s = Math.sin(yaw_rad);
  // Local x runs across the door, with the original stance socket on its centreline.
  const offset = (point[0] - x_m) * c + (point[1] - y_m) * s - stance.local_pos_m[0]!;
  if (!Number.isFinite(offset)) return null;
  const shift = Math.max(-room, Math.min(room, offset)) - offset;
  return [point[0] + shift * c, point[1] + shift * s];
}

/** The shell of FrankenSim's _build_commissary_walkin in Blender-world metres.
 * The moving leaf, sill and supporting floor are handled by the service scene's 3D contacts. */
export function coldRoomWalls(f: ColdRoomFixture): KitchenAabb[] | undefined {
  if ((f.archetype_id !== "NSF-WALKIN-COOLER-14X16" && f.archetype_id !== "NSF-WALKIN-FREEZER-10X14") || !f.pose) return;
  const hinge = f.joints?.find(j => j.joint_id === "cam_lift_door");
  const stance = f.sockets?.find(s => s.socket_id === "stance_front");
  const rack = f.sockets?.find(s => s.socket_id === "rack_dock_interior");
  const sweep = f.swept_volumes?.find(s => s.kind === "door_swing");
  if (!hinge || !stance || !rack || !sweep || f.local_extents_m?.length !== 3) return;
  const [w, d, h] = f.local_extents_m as Vec3;
  const { x_m, y_m, z_m, yaw_rad } = f.pose;
  const wall = Number(rack.local_pos_m?.[2]), front = Number(hinge.pivot_local_m?.[1]);
  const width = sweep.clearance_required_m, lintel = Number(sweep.aabb_world_m?.max_m?.[2]) - z_m;
  const left = Number(stance.local_pos_m?.[0]) - width / 2, right = left + width;
  if (![w, d, h, x_m, y_m, z_m, yaw_rad, wall, front, left, right, lintel].every(Number.isFinite)
    || wall <= 0 || width <= 0 || left < wall || right > w - wall || lintel <= wall || lintel >= h) return;
  // Both installed walk-ins are aligned to the kitchen axes. Keep the original envelope
  // when installing an oblique fixture until the planar solver supports oriented walls.
  const c = Math.cos(yaw_rad), s = Math.sin(yaw_rad);
  if (Math.min(Math.abs(c), Math.abs(s)) > 1e-6) return;
  const boxes: KitchenAabb[] = [];
  function box(id: string, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number) {
    const xa = x_m + c * x0 - s * y0, xb = x_m + c * x1 - s * y1;
    const ya = y_m + s * x0 + c * y0, yb = y_m + s * x1 + c * y1;
    boxes.push({ id: f.fixture_id + "/" + id,
      min_m: [Math.min(xa, xb), Math.min(ya, yb), z_m + z0],
      max_m: [Math.max(xa, xb), Math.max(ya, yb), z_m + z1] });
  }
  box("roof", 0, front, h - wall, w, d, h);
  box("rear", 0, d - wall, wall, w, d, h - wall);
  box("left", 0, front, wall, wall, d - wall, h - wall);
  box("right", w - wall, front, wall, w, d - wall, h - wall);
  box("left-jamb", wall, front, wall, left, front + wall, h - wall);
  box("right-jamb", right, front, wall, w - wall, front + wall, h - wall);
  box("lintel", left, front, lintel, right, front + wall, h - wall);
  // Four shelves share each footprint. The lowest edge determines chassis clearance.
  box("left-shelves", wall + 0.04, front + 0.40, 0.30, wall + 0.58, d - wall - 0.20, 1.925);
  box("right-shelves", w - wall - 0.58, front + 0.40, 0.30, w - wall - 0.04, d - wall - 0.20, 1.925);
  for (const [i, x] of (w >= 3.8 ? [0.30 * w, 0.70 * w] : [0.50 * w]).entries()) {
    box("evaporator-" + i, x - 0.50, d - 0.62, h - wall - 0.32, x + 0.50, d - 0.18, h - wall - 0.04);
  }
  return boxes;
}
