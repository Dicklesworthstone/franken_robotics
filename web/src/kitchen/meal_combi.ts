import {
  Box3,
  BoxGeometry,
  BufferGeometry,
  CylinderGeometry,
  Float32BufferAttribute,
  Mesh,
  Object3D,
} from "three";
import type { KitchenAabb } from "./lie_fleet";
import type { FloorPoint, MealDock } from "./meal_service";
import { fitBroccoliWarmer } from "./meal_warmer";

/** Turn the wide GN pan toward the rails while its far corner is still south of the open leaf. */
export function combiPanApron(goal: FloorPoint, yaw: number): FloorPoint {
  const c = Math.cos(yaw), s = Math.sin(yaw);
  return [goal[0] - .49 * c + .34 * s, goal[1] - .49 * s - .34 * c];
}

/** Translate the full 508 mm width across the control bezel before inserting straight along the rails. */
export function combiPanEntry(goal: FloorPoint, yaw: number): FloorPoint {
  return [goal[0] - .39 * Math.cos(yaw), goal[1] - .39 * Math.sin(yaw)];
}

/** Raise the compact caddy in front of the bank, then hold the oven heading through its bay. */
export function combiCaddyApron(goal: FloorPoint, yaw: number): FloorPoint {
  const c = Math.cos(yaw), s = Math.sin(yaw);
  return [goal[0] - .26 * c + .24 * s, goal[1] - .26 * s - .24 * c];
}

/** Leave the oven/warmer aisle to the south. Keep a loaded pan's full turning radius
 * beyond the cabinet end before crossing to the open side of its holding rack. */
export function combiDepartureRoute(
  obstacles: readonly KitchenAabb[],
  from: FloorPoint,
  goal: FloorPoint,
  pathTo: (a: FloorPoint, b: FloorPoint) => FloorPoint[],
  panRadiusM = 0,
): FloorPoint[] | null {
  const oven = obstacles.find((box) => box.id === "combi-rollin-1"),
    warmer = obstacles.find((box) => box.id === "holding-cab-1");
  if (!oven || !warmer || Math.hypot(goal[0] - from[0], goal[1] - from[1]) < (panRadiusM ? .25 : 1.6)) return null;
  const open = oven.min_m[0] - warmer.max_m[0];
  if (panRadiusM > 0) {
    const rack = obstacles.find(w => w.id === "speedrack-8");
    if (!rack || open < .72 || from[0] > oven.min_m[0] + .04 || goal[0] > warmer.min_m[0]) return null;
    const outside = (rack.max_m[0] + warmer.min_m[0]) / 2;
    const south = Math.min(oven.min_m[1], warmer.min_m[1]) - panRadiusM - .10;
    const points: FloorPoint[] = [];
    if (from[0] > warmer.max_m[0] + .04 && from[1] > south + .04) {
      points.push([Math.max(from[0], warmer.max_m[0] + open / 3), south]);
    }
    if (from[0] > outside + .06) points.push([outside, south]);
    if (points.length || from[1] < goal[1] - .04) points.push([outside, goal[1]]);
    return [...points, goal];
  }
  if (
    open < .72 || from[0] < warmer.max_m[0] + .12 || from[0] > oven.min_m[0] + .04 ||
    from[1] < oven.min_m[1] - .06 || from[1] > oven.max_m[1] + .15
  ) return null;
  const lane = warmer.max_m[0] + Math.min(.36, open / 3);
  const clear: FloorPoint = [lane, Math.min(oven.min_m[1] - .45, warmer.min_m[1] - .55)];
  const onward = pathTo(clear, goal);
  if (!onward.length) return [];
  const route: FloorPoint[] = [];
  // A cook near the warmer first steps away from its face. From the oven side,
  // walk diagonally toward the south exit so the leading foot clears the cabinet end.
  if (from[0] < lane - .045) route.push([lane, from[1]]);
  return [...route, clear, ...onward];
}

/** A loaded carrier must enter the passage between the speed racks already facing the stove.
 * The room has space for the pan in a straight line; a full rotation beside rack 8 catches its corner. */
export function combiDeliveryRoute(
  obstacles: readonly KitchenAabb[],
  from: FloorPoint,
  goal: FloorPoint,
  turnRadiusM: number,
  pathTo: (a: FloorPoint, b: FloorPoint) => FloorPoint[],
  ovenLeaf?: Object3D,
  cargo?: "broccoli-stock" | "side-dressing",
  canSidestep = false,
): FloorPoint[] | null {
  const find = (id: string) => obstacles.find((o) => o.id === id);
  const south = find("speedrack-7"),
    north = find("speedrack-8"),
    west = find("carrier-sealed-2"),
    range = find("range-6b-2"),
    warmer = find("holding-cab-1"),
    oven = find("combi-rollin-1");
  if (!south || !north || !west || !range || !warmer || !oven || !Number.isFinite(turnRadiusM)) return null;
  const aisleY = (south.max_m[1] + north.min_m[1]) / 2,
    rackX = Math.min(south.min_m[0], north.min_m[0]),
    entryX = (west.max_m[0] + rackX) / 2,
    exitX = Math.max(south.max_m[0], north.max_m[0]);
  const front = Math.min(range.min_m[0], oven.min_m[0]), warmerEnd = warmer.max_m[0];
  if (west.max_m[0] >= rackX || south.max_m[1] >= north.min_m[1] || front <= warmerEnd) return null;
  const gate: FloorPoint = [entryX, aisleY];
  const swept = ovenLeaf ? new Box3().setFromObject(ovenLeaf, true) : null;
  const southEdge = Math.min(oven.min_m[1], swept && !swept.isEmpty() ? -swept.max.z : oven.min_m[1]);
  const dressing = cargo ? cargo === "side-dressing" : goal[1] < (oven.min_m[1] + oven.max_m[1]) / 2;
  const caddyLift = dressing && goal[0] < (front + warmerEnd) / 2;
  const runoutX = Math.min(front - Math.max(turnRadiusM, .62) - .12, warmerEnd + (caddyLift ? -.15 : .12));
  const lateralDock = canSidestep && cargo === "broccoli-stock";
  const carryDressing = canSidestep && cargo === "side-dressing";
  const turn: FloorPoint = [carryDressing ? Math.min(runoutX, warmerEnd - .06) : runoutX,
    carryDressing ? Math.min(warmer.min_m[1] - .54, aisleY + .12) : aisleY];
  const doorApproach: FloorPoint = [
    dressing ? (front + warmerEnd) / 2 : warmerEnd + .29,
    Math.min(southEdge - .06, warmer.min_m[1] - .17),
  ];
  const distance = Math.hypot(goal[0] - from[0], goal[1] - from[1]);
  // Square the long chassis to the passage on open floor. Face south to keep the suspended
  // pan clear of the open leaf while reversing north beside the oven.
  const apron = combiBroadsideApron(obstacles, turnRadiusM)!;
  const dressingLaneX = Math.min(goal[0] - .37, warmerEnd + .24);
  const dressingCornerY = Math.min(warmer.min_m[1] - .40, goal[1] - .01);
  if (lateralDock && Math.abs(from[0] - goal[0]) < .06 && from[1] >= apron[1] - .06 &&
    from[1] <= oven.max_m[1] + .06) return [goal];
  if (carryDressing && from[0] >= dressingLaneX - .05 && from[0] <= goal[0] + .06 &&
    (Math.abs(from[1] - goal[1]) < .08 || Math.abs(from[1] - dressingCornerY) < .08)) return [goal];
  if (carryDressing && from[0] >= turn[0] - .08 && from[0] < dressingLaneX - .05 &&
    Math.abs(from[1] - dressingCornerY) < .14) return [[dressingLaneX, dressingCornerY], goal];
  if (!lateralDock && !carryDressing && distance < .50 && from[1] <= goal[1] + .06) return null;
  const points: FloorPoint[] = [];
  const freezer = find("walkin-freezer-10x14") ?? find("walkin-freezer-10x14/roof");
  let start = from;
  if (freezer) {
    const freeEdge = freezer.max_m[0], middle = (freezer.min_m[1] + freezer.max_m[1]) / 2;
    // Leave the hinge on the south side. Turning toward the racks immediately after the
    // backstep sweeps the frozen pan into the end of the open walk-in door.
    if (from[0] > freeEdge && from[0] < freeEdge + 1.55 && Math.abs(from[1] - middle) < .65) {
      start = [freeEdge + 1.067 + turnRadiusM + .10, middle + .72];
      points.push(start);
    }
  }
  const aligned = Math.abs(from[1] - aisleY) < .18;
  const staging = find("preptable-staging-scale"), lastCart = find("carrier-sealed-3");
  const outerX = (exitX + warmer.min_m[0]) / 2;
  const northApronY = north.max_m[1] + turnRadiusM + .24;
  if (carryDressing && staging && lastCart && staging.min_m[1] - lastCart.max_m[1] < 2 * turnRadiusM &&
    from[0] < outerX - .12 && from[1] > aisleY + .22) {
    // The 0.89 m gap beside the scale table admits the body but cannot turn the loaded arm.
    // Cross north of the steel before following the east side of the speed racks.
    const top: FloorPoint = [outerX, Math.max(staging.max_m[1], north.max_m[1]) + turnRadiusM + .18];
    const prefix = pathTo(start, top);
    if (!prefix.length && Math.hypot(start[0] - top[0], start[1] - top[1]) > .10) return [];
    points.push(...prefix, [outerX, aisleY]);
  } else if (from[0] < exitX + .04 && !(from[0] >= entryX - .07 && aligned)) {
    const prefix = pathTo(start, gate);
    if (!prefix.length && Math.hypot(start[0] - gate[0], start[1] - gate[1]) > .10) return [];
    // Traffic can take the freezer load north of the scale table and all the
    // way to the east aisle. Turning back toward the original west gate from
    // there sweeps the leading corner of the GN into the upright of rack 8.
    const east = lateralDock ? prefix.findIndex(p => p[0] >= exitX + .04 && p[1] >= northApronY) : -1;
    if (east < 0) points.push(...prefix);
    else points.push(...prefix.slice(0, east + 1), [outerX, prefix[east]![1]], [outerX, aisleY]);
  }
  const besideRack = from[0] < warmer.min_m[0] && from[1] > aisleY + .12;
  if (!points.length && from[0] >= exitX + .04 && (besideRack || from[1] > goal[1] + .22)) {
    // Align the loaded chassis north of the rack before following its east edge. A diagonal
    // shortcut to the centre of the passage steers the suspended GN pan through the top corner.
    const outer: FloorPoint = [outerX, aisleY];
    const approach: FloorPoint = [outer[0], northApronY];
    const inPassage = Math.abs(from[0] - outer[0]) < .12 && from[1] < approach[1];
    if (!inPassage) {
      const prefix = pathTo(from, approach);
      if (!prefix.length && Math.hypot(from[0] - approach[0], from[1] - approach[1]) > .08) return [];
      points.push(...prefix);
    }
    points.push(outer);
    if (!lateralDock) points.push(turn);
  } else if (!lateralDock && (points.length || from[0] < turn[0] - .13)) {
    points.push(turn);
  }
  if (lateralDock) {
    return [...points, [goal[0], apron[1]], goal];
  }
  if (carryDressing) {
    // Pass south of the holding cabinet via turn, square to the oven at the bay mouth
    // outside the cabinet face, then step straight east onto the combi dock.
    return [...points, [dressingLaneX, dressingCornerY], goal];
  }
  // Stop before the pasta cook's station when raising the compact carrier at its external apron.
  if (caddyLift) return [...points, goal];
  if (points.length || from[1] < doorApproach[1] - .07) points.push(doorApproach);
  // Align with the narrow control-side caddy pocket before turning the carrier toward
  // the cabinet. A diagonal approach swings its bottom across the neighbouring steam pan.
  if (from[0] < goal[0] - .23) {
    points.push(dressing ? [doorApproach[0] - .11, goal[1]] : [doorApproach[0], goal[1] - .22]);
  }
  points.push(goal);
  return points;
}

/** Shared traffic reservation and chassis waypoint for the 1.59 m arm-dog swept hull. */
export function combiBroadsideApron(obstacles: readonly KitchenAabb[], turnRadiusM: number): FloorPoint | null {
  const oven = obstacles.find(o => o.id === "combi-rollin-1"), warmer = obstacles.find(o => o.id === "holding-cab-1");
  if (!oven || !warmer || oven.min_m[0] <= warmer.max_m[0]) return null;
  return [(warmer.max_m[0] + oven.min_m[0]) / 2, Math.min(oven.min_m[1], warmer.min_m[1]) - turnRadiusM - .10];
}

/** Clear the door and the adjacent warming cabinets before an unloaded carrier turns back to its station. */
export function combiServiceExit(
  obstacles: readonly KitchenAabb[],
  stance: FloorPoint,
  chassis: { halfX: number; halfY: number; broadside: boolean },
  crew: readonly KitchenAabb[],
): [FloorPoint, FloorPoint] | null {
  const south = obstacles.find(w => w.id === "speedrack-7"), north = obstacles.find(w => w.id === "speedrack-8");
  const warmer = obstacles.find(w => w.id === "holding-cab-1");
  if (!south || !north || !warmer) return null;
  const centre = (south.max_m[1] + north.min_m[1]) / 2;
  // The dog crosses with its full length across the aisle. Clear the warmer and any
  // stationary cook's projected feet before starting the lateral motion.
  let aisle = Math.min(centre, warmer.min_m[1] - chassis.halfY - .12);
  const end = chassis.broadside ? warmer.min_m[0] : (north.max_m[0] + warmer.min_m[0]) / 2;
  for (const person of [...crew].sort((a, b) => b.min_m[1] - a.min_m[1])) {
    if (person.min_m[0] > stance[0] + chassis.halfX + .08 || person.max_m[0] < end - chassis.halfX - .08 ||
      person.max_m[1] < aisle - chassis.halfY - .08 || person.min_m[1] > aisle + chassis.halfY + .08) continue;
    aisle = Math.min(aisle, person.min_m[1] - chassis.halfY - .08);
  }
  return [[stance[0], aisle], [end, aisle]];
}

/** Cross the speed-rack throat square before the unloaded humanoid pivots toward its next job. */
export function combiRackPassage(obstacles: readonly KitchenAabb[], apron: FloorPoint): [FloorPoint, FloorPoint] | null {
  const south = obstacles.find(w => w.id === "speedrack-7"), north = obstacles.find(w => w.id === "speedrack-8");
  const carrier = obstacles.find(w => w.id === "carrier-sealed-2");
  if (!south || !north || !carrier) return null;
  const centre = (south.max_m[1] + north.min_m[1]) / 2;
  const west = (carrier.max_m[0] + Math.min(south.min_m[0], north.min_m[0])) / 2;
  return [[apron[0], centre], [west, centre]];
}

/** The centre of the fitted pan clears both pairs of wire slides at this height above its seat. */
export const warmerTransitClearanceM = .055;

export interface WarmerApproach {
  standY: number;
  steps: { point: FloorPoint; facing: number; lowerToSlide: boolean }[];
}

/** In the open apron, square the actual pan to the wire slides and then sidestep
 * north. The short facing-held steps keep the GN out of the original open door
 * and allow the cook to lower it before the near rim meets the upper slide. */
export function warmerShelfApproach(
  obstacles: readonly KitchenAabb[], from: FloorPoint, fromYaw: number, facing: number,
  pan: FloorPoint, targetY: number,
): WarmerApproach | undefined {
  const rack = obstacles.find(w => w.id === "speedrack-8"), warmer = obstacles.find(w => w.id === "holding-cab-1");
  if (!rack || !warmer) return;
  const laneX = (rack.max_m[0] + warmer.min_m[0]) / 2, [x, y] = from;
  if (x >= laneX + .40 || x <= laneX - .15 || y >= warmer.min_m[1] - .43) return;
  const turn = facing - fromYaw;
  const side = (pan[0] - x) * Math.sin(turn) + (pan[1] - y) * Math.cos(turn);
  const standY = targetY - side, steps: WarmerApproach["steps"] = [];
  // A west-facing carrier first turns through the clear side toward the cabinet;
  // the south half of this apron is shared with robots travelling to the pass.
  if (Math.cos(turn) < -.1) steps.push({ point: [x, y], facing: facing + Math.PI / 2, lowerToSlide: false });
  steps.push({ point: [x, y], facing, lowerToSlide: false });
  steps.push({ point: [laneX, y], facing, lowerToSlide: true });
  for (let next = y + 1; next < standY - .035; next += 1) {
    steps.push({ point: [laneX, next], facing, lowerToSlide: true });
  }
  steps.push({ point: [laneX, standY], facing, lowerToSlide: true });
  return { standY, steps };
}

/** An empty cook backs away from the occupied cooking line before turning toward the oven. */
export function combiCookExit(
  range: KitchenAabb, oven: KitchenAabb, from: FloorPoint, restFrontX: number,
): { point: FloorPoint; backing: boolean } | null {
  if (from[1] < range.min_m[1] - .50 || from[1] >= oven.min_m[1] - .55 || from[0] <= range.min_m[0] - 1.10) return null;
  // A P95 cook's relaxed hand passes the tipping cradle and the protruding burner knobs here.
  const lane = Math.min(range.min_m[0], restFrontX) - .40;
  const backing = from[0] > lane + .035;
  return { point: [lane, backing ? from[1] : oven.min_m[1] - .50], backing };
}

// Relative to FrankenSim's pan_seat_mid_rail. X points toward the oven back, Z toward the control bank.
const troughSeat = { along: 0, across: -0.183, raise: 0.004 };
// Slide the 305 mm pan 25 mm beyond the trough centre. Its fixed front handling bar
// then clears the inner face of the original closed glass by more than 20 mm.
export const steamPanSeat = { ...troughSeat, across: troughSeat.across + .025 };
export const dressingSeat = { along: 0.366, across: -0.218, raise: 0.238 };
// When the robot squares the caddy on the rack, the raised bail projects 164 mm
// forward. The deeper insertion leaves the glass and pull free to pass it.
export const squareCaddyInsertionM = .043;
/** Heights of the accepted cook pinch while carrying the pan under the control bank or
 * the caddy above its landing shelf. Include the two rigid bail heights in both measurements. */
export function combiTransitPinchM(cargo: "broccoli-stock" | "side-dressing", dock: MealDock): number {
  return dock.work[2] +
    (cargo === "broccoli-stock" ? steamPanSeat.raise + .148 + .085 : dressingSeat.raise + .158 + .040);
}
function seat(node: Object3D, dock: MealDock, s: typeof troughSeat) {
  const c = Math.cos(dock.yaw), n = Math.sin(dock.yaw);
  node.position.set(
    dock.work[0] + c * s.across + n * s.along,
    dock.work[2] + s.raise,
    -dock.work[1] - n * s.across + c * s.along,
  );
  node.rotation.set(0, dock.yaw, 0);
}
export function combiSeat(node: Object3D, dock: MealDock, dressing: boolean) {
  seat(node, dock, dressing ? dressingSeat : steamPanSeat);
}
export function combiTroughSeat(node: Object3D, dock: MealDock) {
  seat(node, dock, troughSeat);
}

/** Fit the donor's closed preview housing with the finite oven cavity behind its original door.
 * The original plinth, chimney, glass, latch and digital controls keep their authored geometry. */
export function fitBroccoliCombi(model: Object3D) {
  fitBroccoliWarmer(model);
  const oven = model.getObjectByName("fx_combi_rollin_1");
  const shell = oven?.getObjectByName("asset_nsf_combi_20pan_rollin_mesh");
  if (!oven || !(shell instanceof Mesh) || shell.userData.foodserviceCavity) return;
  const donor: BufferGeometry = shell.geometry,
    steel = shell.material,
    pos = donor.getAttribute("position"),
    idx = donor.getIndex();
  donor.computeBoundingBox();
  const bounds = donor.boundingBox!,
    w = bounds.max.x,
    back = -bounds.min.z,
    front = -bounds.max.z,
    h = bounds.max.y;
  const door = oven.getObjectByName("fx_combi_rollin_1_cavity_door");
  if (!door) throw new Error("Missing original roll-in combi door");
  const keep: number[] = [];
  for (let i = 0; i < (idx?.count ?? pos.count); i += 3) {
    const tri = [0, 1, 2].map((j) => idx ? idx.getX(i + j) : i + j);
    if (
      tri.every((j) => pos.getY(j) <= 0.04001) ||
      tri.every((j) => pos.getY(j) >= h - 0.061 && pos.getX(j) > 0.1 && pos.getX(j) < 0.33)
    ) keep.push(...tri);
  }
  const remaining = new BufferGeometry();
  for (const [key, attribute] of Object.entries(donor.attributes)) {
    const values: number[] = [];
    for (const i of keep) {
      for (let j = 0; j < attribute.itemSize; j++) values.push(attribute.getComponent(i, j));
    }
    remaining.setAttribute(key, new Float32BufferAttribute(values, attribute.itemSize));
  }
  remaining.computeBoundingBox();
  remaining.computeBoundingSphere();
  shell.geometry = remaining;
  shell.userData.foodserviceCavity = true;
  function plate(name: string, x0: number, x1: number, y0: number, y1: number, z0: number, z1: number) {
    const m = new Mesh(new BoxGeometry(x1 - x0, y1 - y0, z1 - z0), steel);
    m.position.set((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2);
    m.name = name;
    m.castShadow = m.receiveShadow = true;
    oven!.add(m);
  }
  const top = h - 0.06, left = 0.046, fascia = w - 0.183;
  const mid = door.position.y, centre = (w - 0.19) / 2, y = mid + steamPanSeat.raise;
  const sx = centre + dressingSeat.along,
    sy = mid + dressingSeat.raise,
    bayTop = sy + .324,
    inside = sx - .142;
  // The 35 mm overhang beyond the hinge needs a pocket when the glass swings.
  // The latch-side steel stands behind the compressed door gasket.
  plate("combi insulated left wall", 0, left, 0.04, top, -back, -front - .048);
  // The fresh dressing waits in a separate insulated receiving bay below the controller.
  // The entire accessory remains within the original cabinet's surveyed outer footprint.
  plate("combi lower control bank", fascia, w, 0.04, sy - .018, -back, -front - .008);
  plate("combi upper control bank", fascia, w, bayTop, top, -back, -front - .008);
  plate("combi insulated control-side wall", inside - .018, inside, sy - .018, bayTop, -.42, -front - .008);
  plate("combi outer bay wall", w - .012, w, sy - .018, bayTop, -.42, -front - .008);
  plate("combi dressing landing shelf", inside, w - .012, sy - .018, sy, -.42, -front - .008);
  plate("combi dressing bay back", inside - .018, w, sy, bayTop, -back, -.402);
  plate("combi dressing bay ceiling", inside - .018, fascia, bayTop - .012, bayTop, -.42, -front - .008);
  const fasciaMesh = oven.getObjectByName("asset_nsf_combi_20pan_rollin_mesh_1");
  if (fasciaMesh instanceof Mesh) {
    fasciaMesh.geometry.computeBoundingBox();
    const { min, max } = fasciaMesh.geometry.boundingBox!, dx = max.x - min.x, dz = max.z - min.z;
    const half = (low: number, high: number) =>
      new BoxGeometry(dx, high - low, dz).translate(
        (min.x + max.x) / 2,
        (low + high) / 2,
        (min.z + max.z) / 2,
      );
    fasciaMesh.geometry = half(min.y, sy - .018);
    const head = new Mesh(half(bayTop, max.y), fasciaMesh.material);
    head.name = "combi controller bezel";
    oven.add(head);
  }
  plate("combi insulated back wall", left, fascia, 0.04, top, -back, -back + 0.048);
  plate("combi insulated crown", left, fascia, top - 0.043, top, -back + 0.048, -front - .008);
  const z = -(0.42 + troughSeat.across);
  // A removable perforated steam pan rests on two strips above the sloping condensate receiver.
  for (const side of [-1, 1]) {
    const x = centre + side * 0.203;
    plate("combi pan support rail", x - .017, x + .017, y - .009, y, z - .235, z + .162);
  }
  plate("combi runoff trough base", centre - .256, centre + .256, y - .048, y - .043, z - .235, z + .157);
  for (const side of [-1, 1]) {
    const x = centre + side * .255;
    plate("combi runoff trough side", x - .002, x + .002, y - .045, y - .017, z - .235, z + .157);
  }
  const drain = new Mesh(new CylinderGeometry(.012, .012, y - .047, 12), shell.material);
  drain.position.set(centre + .231, (y - .047) / 2, z - .176);
  drain.name = "combi condensate drain pipe";
  oven.add(drain);
  oven.updateWorldMatrix(true, true);
}
