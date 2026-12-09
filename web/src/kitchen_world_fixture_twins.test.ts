/**
 * The kitchen's fixtures as FrankenSim's world holds them (`static/kitchen/world/fixture_twins.json`): built from the
 * same contact solids the scene's own contact layer registers, and true to them. `UPDATE=1` rewrites the asset.
 */
import { expect, test } from "bun:test";
import { Mesh, Scene } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { buildFixtureTwins, fixtureSolidsOf, type FixtureTwin } from "./kitchen/world_fixture_twins";
import { FIXTURE_TWIN_OPTIONS, type FixtureTwinAsset } from "./kitchen/world_fleet";

const dir = new URL("../static/kitchen/", import.meta.url);
const ASSET = new URL("world/fixture_twins.json", dir);
const loader = new GLTFLoader();
const read = (p: string) => Bun.file(new URL(p, dir));
const load = async (p: string) => (await loader.parseAsync(await read(p).arrayBuffer(), "")).scene;

/** The scene's fixture solids, gathered as the page's contact layer gathers them, and the twins built from them. */
const built = (async () => {
  const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", dir).href);
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
  const room = await load("assets/commissary_catering_3200.glb"), scene = new Scene();
  installEquipmentContacts(room, manifest, await load("fixtures/equipment_contacts.glb"));
  const movers = createKitchenMovers(room, manifest);
  scene.add(room, movers.rack);
  const shell = manifest.room_shell;
  const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
  // The contact layer fits the room's fixtures first (the combi's broccoli rail); the twins are built after it.
  new ServiceContacts(room, movers, equipment, manifest.fixtures);
  const leaves = new Set(movers.doors.map((h: { door: unknown }) => h.door));
  const solids = fixtureSolidsOf(room, { skip: (n) => leaves.has(n) });
  for (const [id, s] of fixtureSolidsOf(equipment, {
    skip: (n) => n instanceof Mesh && (n.geometry as { type?: string }).type === "PlaneGeometry",
    fixtureId: (n) => "equipment/" + (n.name || equipment.children.indexOf(n)),
  })) solids.set(id, s);
  const twins = buildFixtureTwins(solids, FIXTURE_TWIN_OPTIONS);
  return { solids, twins, manifest };
})();

const asset = (twins: FixtureTwin[]): FixtureTwinAsset => ({
  voxel_m: FIXTURE_TWIN_OPTIONS.voxelM, min_thickness_m: FIXTURE_TWIN_OPTIONS.minThicknessM,
  max_z_m: FIXTURE_TWIN_OPTIONS.maxZ, fixtures: twins,
});

test("the world's fixture twins are the scene's contact solids, built again the same", async () => {
  const { twins } = await built;
  if (process.env.UPDATE) await Bun.write(ASSET, JSON.stringify(asset(twins)));
  const committed = (await Bun.file(ASSET).json()) as FixtureTwinAsset;
  expect(committed).toEqual(asset(twins));
  const boxes = twins.reduce((a, t) => a + t.boxes.length / 6, 0);
  // Some twenty thousand boxes for 424 thousand contact solids.
  expect(boxes).toBeGreaterThan(10_000);
  expect(boxes).toBeLessThan(40_000);
}, 180_000);

test("every contact solid's corner lies on its fixture's twin, within a voxel", async () => {
  const { solids, twins } = await built;
  const { voxelM, maxZ } = FIXTURE_TWIN_OPTIONS;
  const byId = new Map(twins.map((t) => [t.id, t.boxes]));
  let checked = 0, worst = 0, worstAt = "";
  for (const [id, list] of solids) {
    const boxes = byId.get(id) ?? [];
    for (let s = 0; s < list.length; s += 37) {
      for (const p of list[s]!) {
        if (p[2] > maxZ - voxelM) continue;
        let best = Infinity;
        for (let b = 0; b < boxes.length && best > 0; b += 6) {
          const dx = Math.max(boxes[b]! - p[0], 0, p[0] - boxes[b + 3]!);
          const dy = Math.max(boxes[b + 1]! - p[1], 0, p[1] - boxes[b + 4]!);
          const dz = Math.max(boxes[b + 2]! - p[2], 0, p[2] - boxes[b + 5]!);
          best = Math.min(best, Math.hypot(dx, dy, dz));
        }
        checked++;
        if (best > worst) {
          worst = best;
          worstAt = `${id} (${p.map((v) => v.toFixed(3)).join(", ")})`;
        }
      }
    }
  }
  expect(checked).toBeGreaterThan(20_000);
  // Each box is shrunk onto the geometry inside it, so a corner is on a box (to the rounding of its sides).
  expect(worst, `farthest corner ${worstAt}`).toBeLessThan(1e-3);
}, 180_000);

test("a shelf's bays stay open and a prep table's top stands at its height", async () => {
  const { twins, manifest } = await built;
  const fixture = (id: string) => manifest.fixtures.find((f: { fixture_id: string }) => f.fixture_id === id).world_aabb_m;
  // What a fixture's twins (its room part and its equipment part) fill along a vertical line through a point.
  const column = (fixtureId: string, x: number, y: number) => {
    const spans: [number, number][] = [];
    const mine = (id: string) => id === "fx_" + fixtureId.replaceAll("-", "_") || id.startsWith("equipment/" + fixtureId + "__");
    for (const t of twins.filter((t) => mine(t.id))) for (let b = 0; b < t.boxes.length; b += 6) {
      const bx = t.boxes;
      if (bx[b]! <= x && x <= bx[b + 3]! && bx[b + 1]! <= y && y <= bx[b + 4]!) spans.push([bx[b + 2]!, bx[b + 5]!]);
    }
    spans.sort((a, c) => a[0] - c[0]);
    const merged: [number, number][] = [];
    for (const s of spans) {
      const last = merged.at(-1);
      if (last && s[0] <= last[1] + 1e-4) last[1] = Math.max(last[1], s[1]);
      else merged.push([...s]);
    }
    return merged;
  };
  const shelf = fixture("shelving-pack-1");
  const sx = (shelf.min_m[0] + shelf.max_m[0]) / 2, sy = (shelf.min_m[1] + shelf.max_m[1]) / 2;
  const filled = column("shelving-pack-1", sx, sy);
  const gaps = filled.slice(1).map((s, i) => s[0] - filled[i]![1]).filter((g) => g > 0.2);
  // A bounding box filled the whole 1.83 m; the twin leaves the bays between the shelves open.
  expect(gaps.length, JSON.stringify(filled)).toBeGreaterThanOrEqual(3);
  const table = fixture("preptable-prep-1");
  const top = column("preptable-prep-1", (table.min_m[0] + table.max_m[0]) / 2, (table.min_m[1] + table.max_m[1]) / 2).at(-1)!;
  expect(Math.abs(top[1] - table.max_m[2]), JSON.stringify(top)).toBeLessThan(0.02);
}, 180_000);
