import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { KitchenWorldBindings } from "./kitchen/frankensim_world";
import { BUILTIN_COMMISSARY } from "./kitchen/lie_fleet";
import { WorldFleet } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";

// The shipped wasm32 package (web/static/kitchen/world, built from apps/kitchen_world_wasm).
async function bindings(): Promise<KitchenWorldBindings> {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  return b as KitchenWorldBindings;
}

// The twist box (apps/kitchen_world_wasm, `Controller::set_twist_box`) keeps a humanoid's feet from twisting while it
// walks forward; every controller starts with it on. The kitchen turns it off for every robot: with it the G1 no longer
// made its 15.7 m service route in 75 s (67.7 s without it, as on the module before the box), and in a paired 24-seed
// ensemble of the minestrone shift the G1's box added falls. Each controller is asked, in every world built.
test("the kitchen turns the twist box off for every robot, in every world it builds", async () => {
  const b = await bindings();
  expect(typeof b.KitchenWorld.prototype.set_twist_box).toBe("function");
  const asked: string[] = [];
  const fleet = new WorldFleet({
    KitchenWorld: class extends b.KitchenWorld {
      override set_twist_box(robot: string, on: boolean): void {
        asked.push(`${robot} ${on}`);
        super.set_twist_box!(robot, on);
      }
    },
  }, worldRobotModels());
  const map = BUILTIN_COMMISSARY;
  const spawns = [
    { id: "optimus-01", archetype: "optimus", x: 6.20, y: 3.55, yaw: 0 },
    { id: "g1-01", archetype: "g1", x: 12.30, y: 9.20, yaw: 0 },
    { id: "quad-arm-01", archetype: "quad-arm", x: 6.95, y: 1.55, yaw: 0 },
  ];
  fleet.sync(spawns, map.service_static_aabbs ?? map.static_aabbs);
  expect(asked.sort()).toEqual(["g1-01 false", "optimus-01 false", "quad-arm-01 false"]);
  // A second G1 joins: the world is rebuilt, and every controller is asked again.
  asked.length = 0;
  fleet.sync([...spawns, { id: "g1-02", archetype: "g1", x: 12.30, y: 7.80, yaw: 0 }],
    map.service_static_aabbs ?? map.static_aabbs);
  expect(asked.sort()).toEqual(["g1-01 false", "g1-02 false", "optimus-01 false", "quad-arm-01 false"]);
  for (let k = 0; k < 30; k++) fleet.step(1 / 30);
  for (const id of ["optimus-01", "g1-01", "g1-02", "quad-arm-01"]) {
    expect(fleet.read(id)!.fallen).toBe(false);
    expect(fleet.read(id)!.controller.qpFailures).toBe(0);
  }
  fleet.dispose();
}, 120_000);
