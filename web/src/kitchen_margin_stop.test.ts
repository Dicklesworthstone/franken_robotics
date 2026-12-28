import {beforeAll, describe, expect, test} from 'bun:test';
import {manifestFromKitchenFiles} from './kitchen/lie_fleet';
import {KitchenWalkMap} from './kitchen/meal_navigation';
import {mealStations, type FloorPoint, type MealWorker} from './kitchen/meal_service';
import {MealTraffic, TRAFFIC_STALL_S, type TrafficBlocker} from './kitchen/meal_traffic';
import {MealWorkcell} from './kitchen/meal_workcell';

// A loaded cook who brakes for a robot can come to rest inside a storage rack's margin. No leg from there is clear, so
// the traffic search and the cook's own route both refused, and the line cook held the beans for the rest of the shift.
const asset = '../static/kitchen/assets/commissary_catering_3200';
let room: ReturnType<typeof manifestFromKitchenFiles>;
let range: {point: FloorPoint; yaw: number};
let walk: KitchenWalkMap;

beforeAll(async () => {
  const scene = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
  room = manifestFromKitchenFiles(await Bun.file(new URL(`${asset}.site_metadata.json`, import.meta.url)).json(), scene);
  const soup = mealStations(scene.fixtures).soup;
  range = {point: [...soup.approach] as FloorPoint, yaw: soup.yaw};
  walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);
});

/** Where the line cook stood with the beans: on the public page on 2026-12-28, and in a headless shift that reads the world three ticks late. */
const stops: [string, FloorPoint][] = [['public page', [11.21325080012064, 8.856267727683983]], ['three ticks late', [11.159, 8.857]]];

const gapToFixtures = ([x, y]: FloorPoint) => Math.min(...room.static_aabbs
  .filter(b => b.min_m[2] < 1.85 && b.max_m[2] > 0.025)
  .map(b => Math.max(b.min_m[0] - x, x - b.max_m[0], b.min_m[1] - y, y - b.max_m[1])));

/** The traffic plan after the cook has stood at `at` with the beans for twice the stall time. */
function waiting(at: FloorPoint, blockers?: Map<string, TrafficBlocker>) {
  const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
  const footprint = Array.from({length: 8}, (_, i): FloorPoint =>
    [at[0] + 0.45 * Math.cos(i * Math.PI / 4), at[1] + 0.45 * Math.sin(i * Math.PI / 4)]);
  const cook = {id: 'chef-line', kind: 'person', position: at, yaw: 0, footprint, activity: 'crossing', carrying_kg: 3} as const;
  traffic.observe(0, [cook]);
  expect(traffic.plan(cook.id, at, range.point, range.yaw).state).toBe('hold');
  for (let t = 0; t < 2 * TRAFFIC_STALL_S && traffic.current(cook.id)!.state === 'hold'; t += 1 / 30) traffic.observe(1 / 30, [cook], blockers);
  return traffic;
}

/** Every leg stays on open floor, apart from the way out of the margin, which never gets closer to a fixture. */
function expectWayOut(from: FloorPoint, route: FloorPoint[]) {
  expect(route.length).toBeGreaterThan(0);
  expect(Math.hypot(route.at(-1)![0] - range.point[0], route.at(-1)![1] - range.point[1])).toBeLessThan(1e-6);
  const held = gapToFixtures(from);
  let a = from, walked = 0, open = false;
  for (const b of route) {
    const length = Math.hypot(b[0] - a[0], b[1] - a[1]), n = Math.max(1, Math.ceil(length / 0.01));
    for (let i = 1; i <= n; i++) {
      const p: FloorPoint = [a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n];
      expect(gapToFixtures(p)).toBeGreaterThan(held - 1e-5);
      if (!open) open = walk.clear(p, p);
      else expect(walk.clear(p, p)).toBe(true);
      if (walked + length * i / n > 0.30) expect(open).toBe(true);
    }
    walked += length;
    a = b;
  }
}

describe('a cook who braked inside a fixture margin', () => {
  test.each(stops)('gets a traffic route to the range (%s)', (_, at) => {
    expect(walk.clear(at, at)).toBe(false);
    const traffic = waiting(at);
    expect(traffic.mayLeaveMargin('chef-line')).toBe(true);
    const plan = traffic.current('chef-line')!;
    expect(plan.state).toBe('go');
    expectWayOut(at, plan.route);
  });

  test('stays while a fixture is touching them: the step off that contact comes first', () => {
    const at = stops[0]![1];
    const pin = new Map<string, TrafficBlocker>([
      ['chef-line', {fraction: 0, agents: [], bodyFixture: {id: 'fx_speedrack_7', away: [1, 0], arm: 'R'}}],
    ]);
    const traffic = waiting(at, pin);
    expect(traffic.mayLeaveMargin('chef-line')).toBe(false);
    expect(traffic.current('chef-line')!.state).toBe('hold');
  });

  test.each(stops)('gets a walking route from the workcell (%s)', (_, at) => {
    const wide = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.66, 1.85, true);
    // The route planner of the workcell with the maps it plans on, without a crew around it.
    const cell = Object.assign(Object.create(MealWorkcell.prototype), {
      traffic: waiting(at), walkMap: walk, tallCookAisles: wide, loadedAisles: new Map(), transitMaps: new Map(), people: [{staff_id: 'chef-line', preset: 'p95'}],
    }) as MealWorkcell;
    const worker = {id: 'chef-line', role: 'cook', position: at} as MealWorker;
    expectWayOut(at, cell['path'](at, range.point, worker));
  });

  test('is not led out from under a fixture, nor rerouted on open floor', () => {
    const calls: FloorPoint[] = [];
    const onward = (p: FloorPoint) => { calls.push(p); return [range.point]; };
    const rack = room.static_aabbs.find(b => b.id === 'speedrack-7')!;
    const x = (rack.min_m[0] + rack.max_m[0]) / 2;
    // Only 15 cm from the rack, in it, and in the middle of the aisle.
    expect(walk.routeOffMargin([x, rack.max_m[1] + 0.15], onward)).toEqual([]);
    expect(walk.routeOffMargin([x, (rack.min_m[1] + rack.max_m[1]) / 2], onward)).toEqual([]);
    expect(walk.clear([10.154, 8.508], [10.154, 8.508])).toBe(true);
    expect(walk.routeOffMargin([10.154, 8.508], onward)).toEqual([]);
    expect(calls).toEqual([]);
  });

  test('leads away from a wall as well', () => {
    const empty = new KitchenWalkMap(4, 4, [], 0.30, 1.85), goal: FloorPoint = [0.4, 3];
    expect(empty.clear([0.25, 2], [0.25, 2])).toBe(false);
    const route = empty.routeOffMargin([0.25, 2], start => empty.route(start, goal));
    expect(route.at(-1)).toEqual(goal);
    expect(route[0]![0]).toBeGreaterThanOrEqual(0.30);
    // Closer than the step allows: stay.
    expect(empty.routeOffMargin([0.15, 2], start => empty.route(start, goal))).toEqual([]);
  });
});
