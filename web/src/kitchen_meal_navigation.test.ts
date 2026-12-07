import { expect, test } from "bun:test";
import { manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { mealStations } from "./kitchen/meal_service";

const assets = "../static/kitchen/assets/commissary_catering_3200.";
const model = await Bun.file(new URL(assets + "scene3d.v1.json", import.meta.url)).json();
const metadata = await Bun.file(new URL(assets + "site_metadata.json", import.meta.url)).json();
const room = manifestFromKitchenFiles(metadata, model);
const docks = Object.entries(mealStations(model.fixtures));

for (const [radius, height] of [[0.27, 1.60], [0.32, 1.74]] as const) {
  test(`the actual food stations are connected with ${radius} m clearance`, () => {
    const map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, radius, height);
    for (const [from, start] of docks) {
      for (const [to, end] of docks) {
        const path = map.route(start.approach, end.approach);
        expect(path.length, `${from} → ${to}`).toBeGreaterThan(0);
        let at = start.approach;
        for (const next of path) {
          expect(map.clear(at, next)).toBe(true);
          at = next;
        }
        expect(at).toEqual(end.approach);
      }
    }
    expect(map.route([1, 2], docks[0]![1].approach)).toEqual([]); // Inside the walk-in shell.
  });
}
