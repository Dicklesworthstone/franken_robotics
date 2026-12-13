/** bun src/kitchen_phone_smoke.ts [site origin] — requires Playwright WebKit. */
import assert from "node:assert/strict";
import { webkit, type Page } from "playwright-core";

type KitchenWindow = typeof globalThis & {
  __KITCHEN_DEMO__: { getStats(): {
    error: string | null;
    renderReady: boolean;
    stateLive: boolean;
    worldPhysics: { builds: number } | null;
    tick: number;
    fpvFrames: number;
    rendererRoute: string;
    equipmentFixtures: string[];
    wmMode: string;
    checkpointBytes: number;
  } };
};

export async function checkPhoneKitchen(phone: Page, delay?: "scene" | "cold") {
  const heavy: string[] = [];
  const three = ["/kitchen/vendor/three/build/three.module.js", "/kitchen/vendor/three/build/three.core.js"];
  const rendererRequests: string[] = [];
  phone.on("request", request => {
    const path = new URL(request.url()).pathname;
    if (three.includes(path)) rendererRequests.push(path);
    if (/^\/kitchen\/(badas\/|f3d\/|equipment\.mjs|staff\/p\d+\.glb)/.test(path)) heavy.push(path);
  });
  const fits = () => phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth);
  if (delay) {
    // A fresh phone should discover both renderer modules from the HTML,
    // even while the app bundle is still in flight.
    const app = Promise.withResolvers<void>();
    await phone.route("**/kitchen/app-*.js", async route => {
      await app.promise;
      await route.continue();
    });
    // Hold one real download until the independent ones have started.
    // A serial dependency would leave a cold phone waiting on this request.
    const [slow, ...independent] = delay === "scene"
      ? ["**/assets/commissary_catering_3200.glb", "**/world/fixture_twins.json"] as const
      : ["**/twin/frob_kitchen_cold_bg.wasm", "**/thermal/fs_kitchen_engine_bg.wasm", "**/staff/chef_rig_p50.glb"] as const;
    const release = Promise.withResolvers<void>();
    await phone.route(slow, async route => {
      await release.promise;
      await route.continue();
    });
    try {
      await Promise.all([
        Promise.all(three.map(path => phone.waitForRequest("**" + path))).finally(app.resolve),
        ...[slow, ...independent].map(path => phone.waitForRequest(path)),
        phone.goto("/kitchen/", {waitUntil: "domcontentloaded"}),
      ]);
    } finally {
      app.resolve();
      release.resolve();
    }
  } else await phone.goto("/kitchen/");
  assert(await fits(), "Kitchen overflows the phone");
  // The app exports getStats before its first fetch. Require real work from
  // the world, renderer and robot camera before testing the touch controls.
  await phone.waitForFunction(() => {
    const s = (globalThis as KitchenWindow).__KITCHEN_DEMO__?.getStats();
    if (s?.error) throw new Error(s.error);
    return s?.renderReady && s.stateLive && (s.worldPhysics?.builds ?? 0) > 0 && s.tick > 10 && s.fpvFrames > 0;
  }, undefined, { timeout: 90_000 });
  const stats = await phone.evaluate(() => (globalThis as KitchenWindow).__KITCHEN_DEMO__.getStats());
  assert.equal(stats.rendererRoute, "webgl2");
  assert.equal(stats.equipmentFixtures.length, 0);
  assert.equal(stats.wmMode, "paused");
  assert.equal(stats.checkpointBytes, 0);
  assert(await phone.locator("#viewport canvas").isVisible());
  assert(await phone.locator("#stage-message").isHidden());
  for (const tab of ["control", "fleet", "scenarios", "vision"] as const) {
    await phone.locator(`#mobile-tabs button[data-tab="${tab}"]`).tap();
    assert.equal(await phone.locator("#workspace").getAttribute("data-mobile-tab"), tab);
    assert(await fits(), `Kitchen overflows in ${tab}`);
  }
  await phone.waitForFunction(({tick, frames}) => {
    const s = (globalThis as KitchenWindow).__KITCHEN_DEMO__.getStats();
    return s.tick > tick && s.fpvFrames > frames;
  }, {tick: stats.tick, frames: stats.fpvFrames});
  assert.deepEqual(heavy, []);
  if (delay) assert.deepEqual(rendererRequests.sort(), three.sort(), "Renderer modules should each load once");
}

async function movingPatrol(phone: Page) {
  await phone.waitForURL("**/kitchen/patrol/");
  const robot = phone.locator("#floor g[transform]").first();
  await robot.waitFor();
  await phone.waitForFunction(before =>
    document.querySelector("#floor g[transform]")?.getAttribute("transform") !== before,
    await robot.getAttribute("transform"));
  return robot;
}

if (import.meta.main) {
  const browser = await webkit.launch();
  try {
    const openPhone = (desktopSite = false) => browser.newPage({
      baseURL: new URL(process.argv[2] ?? "http://localhost:8787").origin,
      viewport: { width: 440, height: 956 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true,
      userAgent: desktopSite
        ? "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/27.0 Safari/605.1.15"
        : "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 Version/27.0 Mobile/15E148 Safari/604.1",
    });
    const errors: string[] = [];
    for (const desktopSite of [false, true]) {
      const primary = await openPhone(desktopSite);
      primary.on("pageerror", error => errors.push(error.message));
      await checkPhoneKitchen(primary, desktopSite ? "scene" : "cold");
      await primary.close();
    }
    console.log("WebKit 3D service, world, camera and touch controls passed in phone and desktop-site modes");
    // The WebGL2 API can exist even when the graphics process refuses a
    // fresh context. Let Three.js handle the refusal during real startup.
    const refused = await openPhone();
    refused.on("pageerror", error => errors.push(error.message));
    await refused.addInitScript(() => {
      HTMLCanvasElement.prototype.getContext = new Proxy(HTMLCanvasElement.prototype.getContext, {
        apply(getContext, canvas, args) {
          if (args[0] === "webgl2") return null;
          return Reflect.apply(getContext, canvas, args);
        },
      });
    });
    await refused.goto("/kitchen/?renderer=webgl2");
    await refused.locator("#stage-status", {hasText: /Error creating WebGL context/i}).waitFor();
    assert.equal(new URL(refused.url()).search, "?renderer=webgl2");
    await refused.goto("/kitchen/");
    await movingPatrol(refused);
    await refused.close();
    console.log("Refused WebGL2 context preserved the explicit renderer error and recovered a default visit");
    // A fresh context is essential here. WebKit can satisfy a modulepreload
    // from its memory cache without ever reaching the intercepted request.
    const phone = await openPhone();
    phone.on("pageerror", error => errors.push(error.message));
    await phone.route("**/kitchen/app-*.js", route => route.abort());
    await phone.goto("/kitchen/");
    await phone.locator("#stage-status", {hasText: "failed to start"}).waitFor();
    await phone.addInitScript(() => {
      Object.defineProperty(globalThis, "WebAssembly", { value: undefined });
      Object.defineProperty(globalThis, "WebGL2RenderingContext", { value: undefined });
    });
    await phone.getByRole("link", { name: "Open live 2D patrol" }).tap();
    const robot = await movingPatrol(phone);
    await phone.locator("#pause").tap();
    const position = await robot.getAttribute("transform");
    const fixtures = phone.locator("#floor rect");
    const count = await fixtures.count();
    assert(count > 10);
    await phone.locator("#rack").tap();
    assert.equal(await fixtures.count(), count + 1);
    assert.equal(await robot.getAttribute("transform"), position);
    await phone.unroute("**/kitchen/app-*.js");
    await phone.goto("/kitchen/");
    await movingPatrol(phone);
    assert.deepEqual(errors, []);
    console.log("Module failure recovery and live 2D patrol without WebGL or WebAssembly passed");
  } finally {
    await browser.close();
  }
}
