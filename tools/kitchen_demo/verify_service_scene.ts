/** Exercise the published kitchen page through Chrome. Accept either an existing launcher URL or a built site. */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
import { parseArgs } from "node:util";

const { chromium } = createRequire(new URL("../../web/package.json", import.meta.url))("playwright-core");
const { values } = parseArgs({
  options: {
    site: { type: "string" },
    url: { type: "string" },
    seconds: { type: "string", default: "5" },
    timeout: { type: "string", default: "120" },
    screenshot: { type: "string" },
    video: { type: "string" },
    pours: { type: "string", default: "0" },
    job: { type: "string" },
    renderer: { type: "string", default: "webgl2" },
    mode: { type: "string", default: "hybrid" },
    opening: { type: "string", default: "storage" },
    complete: { type: "boolean", default: false },
    speed: { type: "string", default: "1" },
  },
});
const site = resolve(values.site ?? "web/out"),
  seconds = Number(values.seconds),
  timeout = Number(values.timeout),
  pours = Number(values.pours);
assert(seconds > 0 && timeout > 0 && timeout < 3500);
assert(values.opening === "storage" || values.opening === "pass");
assert(values.mode === "hybrid" || values.mode === "human");
assert(values.speed === "1" || values.speed === "2");
assert(Number.isInteger(pours) && pours >= 0 && pours <= 75);
if (!values.url) {
  assert(await Bun.file(resolve(site, "kitchen/index.html")).exists(), "Build the kitchen site first");
}
const staticSite = values.url ? null : Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const pathname = decodeURIComponent(new URL(request.url).pathname),
      file = resolve(site, "." + pathname + (pathname.endsWith("/") ? "index.html" : ""));
    if (!file.startsWith(site + sep)) return new Response(null, { status: 403 });
    const asset = Bun.file(file);
    return await asset.exists() ? new Response(asset) : new Response(null, { status: 404 });
  },
});
const url = new URL(values.url ?? new URL("/kitchen/", staticSite!.url).href);
url.searchParams.set("renderer", values.renderer!);
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: [
    "--use-gl=angle",
    "--use-angle=metal",
    "--enable-gpu",
    "--enable-unsafe-webgpu",
    "--ignore-gpu-blocklist",
  ],
});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors: string[] = [];
  page.on("pageerror", (e: Error) => errors.push(e.message));
  const stats = () => page.evaluate(() => (window as any).__KITCHEN_DEMO__?.getStats());
  await page.goto(url.href);
  await page.waitForFunction(
    () => {
      const s = (window as any).__KITCHEN_DEMO__?.getStats();
      return (s?.renderReady && s.tick > 0) || s?.error;
    },
    null,
    { timeout: 60000 },
  );
  const first = await stats();
  assert(!first.error, first.error);
  assert.deepEqual(first.robotArchetypes, ["optimus", "g1", "quad-arm"]);
  assert.equal(first.physicsBackend, "rust-wasm-delassus-frob-lie");
  assert.equal(first.meal.people.length, 2);
  assert(first.meal.people.every((p: any) => p.volumes === 15));
  if (values.mode !== "hybrid" || values.opening !== "storage") {
    await page.locator("#meal-crew").selectOption(values.mode);
    await page.locator("#meal-opening").selectOption(values.opening);
    await page.locator("#meal-start").click();
  }
  if (values.speed === "2") {
    const speed = page.locator("#speed-scale");
    await speed.click();
    await speed.click();
    assert.equal(await speed.textContent(), "2× Speed");
  }
  if (values.opening === "pass") {
    assert.equal(await page.locator("#meal-view").getAttribute("aria-pressed"), "true");
  }
  if (values.video) {
    await page.screencast.start({ path: resolve(values.video), size: { width: 1440, height: 900 } });
  }
  const poured = (meal: { portions: { soup: number; pasta: number; broccoli: number } }) =>
    meal.portions.soup + meal.portions.pasta + meal.portions.broccoli;
  const start = performance.now();
  let last = await stats(), lastLog = -Infinity;
  while (performance.now() - start < 1000 * timeout) {
    last = await stats();
    assert(!last.error, last.error);
    if (
      last.meal.elapsedS >= seconds && (!values.job || last.meal.completed.includes(values.job)) &&
      (!values.complete || last.meal.finished) && poured(last.meal) >= pours
    ) break;
    if (performance.now() - lastLog > 12000) {
      console.log(
        JSON.stringify({
          elapsedS: last.meal.elapsedS,
          completed: last.meal.completed,
          portions: last.meal.portions,
          assignments: last.meal.assignments,
          people: last.meal.people,
          contact: last.meal.contacts[0],
          ms: last.meal.contactStats?.ms,
        }),
      );
      lastLog = performance.now();
    }
    await Bun.sleep(500);
  }
  const final = await stats();
  if (values.screenshot) await page.screenshot({ path: values.screenshot });
  if (values.video) await page.screencast.stop();
  console.log(
    JSON.stringify({
      renderer: final.renderer,
      physics: final.physicsBackend,
      robots: final.robotArchetypes,
      fps: final.fps,
      speed: values.speed,
      simRate: final.simSecondsPerWallSecond,
      meal: final.meal,
      errors,
    }),
  );
  assert.deepEqual(errors, []);
  assert.equal(final.meal.mode, values.mode);
  assert.equal(final.meal.startAt, values.opening);
  assert.equal(final.robotCount, values.mode === "human" ? 0 : 3);
  assert(final.meal.elapsedS >= seconds, "The service clock stalled");
  assert(
    final.meal.contactStats?.staticSolids > 1000 && final.meal.contactStats.bodies >= 30,
    "The real kitchen solids and crew must participate",
  );
  if (values.job) assert(final.meal.completed.includes(values.job), "Did not complete " + values.job);
  if (values.job === "knife" || values.complete && values.opening === "storage") {
    assert(final.meal.carrotCuts.strokes > 0 && final.meal.carrotCuts.fractureWorkJ > 0);
  }
  assert(poured(final.meal) >= pours, "The requested number of physical pours did not occur");
  if (values.complete) {
    assert(final.meal.finished, "Service did not finish");
    assert.deepEqual(final.meal.portions, { soup: 25, pasta: 25, broccoli: 25 });
    assert.equal(final.meal.dishes.length, 5);
    assert.equal(final.meal.side.served.length, 5);
  }
  if (values.opening === "pass" && final.robotCount > 0) {
    const dog = page.locator("#fleet button.robot").filter({ hasText: "Robot dog with arm" });
    await dog.click();
    assert.equal(await dog.getAttribute("aria-pressed"), "true");
    assert.equal(await page.locator("#inspect").getAttribute("aria-pressed"), "true");
    assert.equal(await page.locator("#workspace").getAttribute("data-hud-hidden"), "false");
    await page.locator("#eye-pov").click();
    assert.equal(await page.locator("#eye-pov").getAttribute("aria-pressed"), "true");
    assert.deepEqual(errors, []);
  }
} finally {
  await browser.close();
  staticSite?.stop(true);
}
