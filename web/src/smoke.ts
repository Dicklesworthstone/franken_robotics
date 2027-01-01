/**
 * Drives a running site in Chrome: every figure mounts, the controls change what they should, search and the palette
 * work, nothing overflows on a phone, and every share card is an image of the size it claims.
 *
 *   bun run smoke                                  # the local preview
 *   bun run smoke https://frankenrobotics.com      # a deployment
 */
import assert from "node:assert/strict";
import { chromium, type Page } from "playwright-core";
import { checkPhoneKitchen } from "./kitchen_phone_smoke";

const base = new URL(process.argv[2] ?? "http://localhost:8787").origin;
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: [
    ...(process.platform === "darwin" ? ["--use-gl=angle", "--use-angle=metal"] : []),
    "--enable-gpu", "--enable-unsafe-webgpu", "--ignore-gpu-blocklist",
  ],
});
const errors: string[] = [];
const watch = (page: Page) => {
  page.on("pageerror", (e) => errors.push(`${page.url()}: ${e.message}`));
  page.on("response", (r) => {
    if (r.status() >= 400 && !r.url().endsWith("/no-such-page/")) errors.push(`${r.status()} ${r.url()}`);
  });
  return page;
};
const overflow = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth - innerWidth);

/** Check the first screen independently of the model download and later roadmap. */
async function checkHome(width: number, height: number, mode: "plain" | "no-webgl" | "interactive") {
  const page = watch(await browser.newPage({
    baseURL: base, viewport: { width, height }, javaScriptEnabled: mode !== "plain", reducedMotion: "reduce",
  }));
  const run = { route: base + "/", width, height, mode };
  try {
    if (mode === "no-webgl") await page.addInitScript(() => {
      const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = new Proxy(get, {
        apply(target, canvas, args) {
          return /webgl/i.test(args[0]) ? null : Reflect.apply(target, canvas, args);
        },
      });
    });
    await page.goto("/");
    await page.evaluate(() => document.fonts.ready);
    const hero = page.locator("#fig-lineup");
    const link = hero.getByRole("link", { name: /kitchen/i });
    assert.equal(await link.getAttribute("href"), "/kitchen/");
    const box = await link.boundingBox();
    assert(box && box.y >= 0 && box.y + box.height <= height && box.x >= 0 && box.x + box.width <= width,
      "Kitchen link outside the first screen " + JSON.stringify(box));
    const intro = await hero.locator(".lede").innerText();
    assert.match(intro, /simulation/i);
    assert.doesNotMatch(intro, /BADAS|WebGPU|Applied/i);
    assert.equal(await hero.locator(".cta a").first().getAttribute("href"), "/kitchen/");
    assert.match(await hero.locator("#fit-note").innerText(), /width.*headroom.*clear floor.*first limit/i);
    const pill = hero.locator(".pill");
    const bounds = await pill.boundingBox();
    assert(bounds && bounds.x >= 0 && bounds.x + bounds.width <= width,
      "Gate count outside the first screen " + JSON.stringify(bounds));
    const count = (await pill.textContent())?.match(/\d+ gates? passed/)?.[0];
    assert(count && (await page.locator(".libcta .lede").textContent())?.includes(count), "Gate counts disagree");
    for (const id of ["batch", "preflight"]) {
      const card = page.locator(`.stats a[href="#${id}"]`);
      const label = card.locator("strong");
      assert(await label.isVisible());
      assert.match(await label.innerText(), /target|budget|goal|aim|planned|proposed/i);
    }
    const status = hero.locator(".console-out");
    if (mode === "no-webgl") await hero.locator(".noscript").waitFor({ state: "attached" });
    if (mode !== "interactive") {
      assert(!await status.isVisible(), "Exposed an uninitialized count");
      assert.equal(await hero.locator("[data-n=fits]").textContent(), "—");
    } else {
      await page.locator("#fig-lineup[data-live]").waitFor({ timeout: 20_000 });
      const tally = async () => {
        const total = Number(await status.locator("[data-total]").innerText());
        assert.equal(total, width < 760 ? 56 : 99);
        const buckets = (await status.locator("[data-n]").allInnerTexts()).map(Number);
        assert.equal(buckets.length, 4);
        assert(buckets.every(n => Number.isInteger(n) && n >= 0));
        assert.equal(buckets.reduce((sum, n) => sum + n), total);
        const description = await hero.locator("canvas").getAttribute("aria-label");
        assert(description?.includes(`${buckets[0]} of ${total} robots fit by size`), description ?? "No label");
        return buckets[0]!;
      };
      await tally();
      const hall = hero.getByRole("button", { name: "Open hall" });
      await hall.press("Enter");
      const spacious = await tally();
      const shelf = hero.getByRole("button", { name: "Low shelf" });
      await shelf.press("Space");
      assert(spacious > await tally());
      assert.equal(await status.getAttribute("aria-live"), "polite");
      assert.equal(await shelf.getAttribute("aria-pressed"), "true");
      const slider = hero.getByRole("slider", { name: "Headroom" });
      assert.equal(await slider.getAttribute("aria-describedby"), "fit-note");
      await slider.press("ArrowUp");
      assert.equal(await slider.getAttribute("aria-valuetext"), "0.43 m");
      assert.match(await hero.locator("canvas").getAttribute("aria-label") ?? "", /headroom 0\.43 m/);
      await tally();
      await link.press("Enter");
      await page.waitForURL(url => url.pathname === "/kitchen/");
      assert(await page.locator("#viewport").count());
      const guide = await page.locator("#wm-panel #model-guide").innerText();
      assert.match(guide, /preview.*(?:paused|loading|without|before|unavailable|off)/i);
      assert.match(guide, /WebGPU.*prediction.*Applied.*Baseline/i);
    }
    const fit = mode === "interactive" ? "keyboard, geometry, tally, navigation" : "static fit explanation, no score";
    console.log(JSON.stringify({ ...run, count, checks: "kitchen link, targets, gate agreement, " + fit +
      (mode === "interactive" ? ", kitchen preview and applied control" : "") }));
  } catch (error) {
    console.error(JSON.stringify({ ...run, firstDiscrepancy: String(error) }));
    throw error;
  } finally {
    await page.close();
  }
}

try {
  for (const [w, h] of [[390, 844], [1440, 900]] as const)
    for (const mode of ["plain", "no-webgl", "interactive"] as const) await checkHome(w, h, mode);
  // Hold the real 3D module while a visitor picks a robot from the static catalog.
  const cold = watch(await browser.newPage({ baseURL: base }));
  let releaseStage!: () => void;
  const stageGate = new Promise<void>(resolve => { releaseStage = resolve; });
  const stageChunk = (url: URL) => /^\/assets\/stage-[^/]+\.js$/.test(url.pathname);
  await cold.route(stageChunk, async route => { await stageGate; await route.continue(); });
  try {
    const requested = cold.waitForRequest(request => stageChunk(new URL(request.url())));
    await cold.goto("/", { waitUntil: "domcontentloaded" });
    const picker = cold.locator("#fig-stage");
    await picker.scrollIntoViewIfNeeded();
    await requested;
    const g1 = picker.locator('button[data-robot-id="g1"]');
    await g1.click();
    assert.equal(await picker.getAttribute("data-ready"), null);
    const selected = picker.getByRole("radio", { checked: true });
    const link = picker.locator("[data-kitchen-link]");
    assert.equal(await selected.getAttribute("data-robot-id"), "g1");
    assert.equal(await link.getAttribute("href"), "/kitchen/?robot=g1");
    await g1.press("ArrowLeft");
    const previous = await selected.getAttribute("data-robot-id");
    assert(previous && previous !== "g1");
    assert.equal(await link.getAttribute("href"), `/kitchen/?robot=${previous}`);
    await selected.press("ArrowRight");
    releaseStage();
    await cold.locator("#fig-stage[data-ready]").waitFor();
    assert.equal(await selected.getAttribute("data-robot-id"), "g1");
    assert.equal(await link.getAttribute("href"), "/kitchen/?robot=g1");
    assert.equal(await picker.locator("[data-links]").textContent(), String(await picker.locator("[data-rows] tr").count()));
  } finally {
    releaseStage();
    await cold.close();
  }
  const page = watch(await browser.newPage({ baseURL: base, viewport: { width: 1440, height: 900 } }));

  /* The hero: live, and its count follows the place. */
  await page.goto("/");
  await page.locator("#fig-lineup[data-live]").waitFor({ timeout: 20_000 });
  const fits = async () => Number(await page.locator("#fig-lineup [data-n=fits]").first().innerText());
  await page.getByRole("button", { name: "Open hall" }).click();
  await page.waitForTimeout(400);
  const hall = await fits();
  await page.getByRole("button", { name: "Low shelf" }).click();
  await page.waitForTimeout(400);
  const shelf = await fits();
  assert(hall > shelf && shelf > 0, `The hall fits ${hall} and the shelf ${shelf}`);

  /* Every figure mounts when it comes on screen, without an error. */
  // Drawn by the server, with nothing to run.
  const still = ["loop"];
  const ids = (await page.locator("[data-fig]").evaluateAll((all) => all.map((e) => [e.id, (e as HTMLElement).dataset.fig!])))
    .filter(([, fig]) => !still.includes(fig!))
    .map(([id]) => id!);
  assert.equal(ids.length, 20);
  for (const id of ids) {
    await page.evaluate((x) => document.getElementById(x)!.scrollIntoView({ block: "center", behavior: "instant" }), id);
    await page.locator(`#${id}[data-ready]`).waitFor({ timeout: 20_000 }).catch(() => {
      throw Error(`${id} did not mount`);
    });
  }

  /* A few controls do what their labels say. */
  await page.evaluate(() => document.querySelector("#fig-stories")!.scrollIntoView({ block: "center", behavior: "instant" }));
  await page.locator("#fig-stories [data-next]").click();
  assert.equal(await page.locator("#fig-stories [data-at]").innerText(), "2 of 12");
  await page.evaluate(() => document.querySelector("#fig-constructions")!.scrollIntoView({ block: "start", behavior: "instant" }));
  await page.locator('#fig-constructions [data-i="5"]').click();
  await page.locator("#fig-constructions [data-card] .num", { hasText: "06" }).waitFor();
  assert.equal(new URL(page.url()).pathname, "/");
  await page.evaluate(() => document.querySelector("#fig-stance")!.scrollIntoView({ block: "center", behavior: "instant" }));
  await page.getByRole("button", { name: "1/5 m" }).click();
  await page.locator("#fig-stance", { hasText: "No controller can balance it" }).waitFor();

  // A refused robot leaves its later stages listed and unrun.
  await page.evaluate(() => document.querySelector("#fig-preflight")!.scrollIntoView({ block: "center", behavior: "instant" }));
  await page.locator("#fig-preflight .unrun").first().waitFor();
  const rows = await page.locator("#fig-preflight .stages > *").evaluateAll((all) =>
    all.map((e) => [getComputedStyle(e).position, e.getBoundingClientRect().height > 20] as const),
  );
  assert.equal(rows.length, 8);
  assert(rows.every(([position, tall]) => position !== "fixed" && tall), "A preflight row left its list");
  // Only the chrome is fixed to the window.
  const fixed = await page.evaluate(() =>
    [...document.querySelectorAll("main *")].filter((e) => getComputedStyle(e).position === "fixed").map((e) => e.className),
  );
  assert.deepEqual(fixed, []);

  // An output is labelable, so a slider inside the same label needs its own name.
  const unnamed = await page.evaluate(() =>
    [...document.querySelectorAll("input")].filter((e) => !e.getAttribute("aria-label") && !e.labels?.length).length,
  );
  assert.equal(unnamed, 0, "Unnamed controls");

  /* The palette, from the keyboard. */
  await page.keyboard.press("/");
  const palette = page.locator("dialog.palette[open]");
  await palette.waitFor();
  await page.keyboard.type("Nemesis");
  await palette.locator('[role="option"]').first().waitFor({ timeout: 20_000 });
  await page.keyboard.press("Escape");
  await palette.waitFor({ state: "hidden" });

  /* A landing-page body opens as the selected robot in the kitchen. */
  const stage = page.locator("#fig-stage");
  const landingIds = await stage.getByRole("radio").evaluateAll((buttons) =>
    buttons.map((button) => button.getAttribute("data-robot-id")).sort(),
  );
  assert(landingIds.includes("humanoid") && landingIds.includes("optimus") && landingIds.includes("g1"));
  // The G1 is drawn with Unitree's own meshes, from a pack fetched only when it is picked.
  const pack = page.waitForResponse((r) => new URL(r.url()).pathname === "/figures/g1.bin");
  await stage.locator('button[data-robot-id="g1"]').click();
  assert.equal((await pack).status(), 200);
  const optimus = stage.locator('button[data-robot-id="optimus"]');
  await optimus.click();
  const selected = stage.getByRole("radio", { checked: true });
  const tryKitchen = stage.getByRole("link", { name: /^Try in kitchen with / });
  assert.equal(await tryKitchen.getAttribute("href"), "/kitchen/?robot=optimus");
  await optimus.press("ArrowLeft");
  const neighbour = await selected.getAttribute("data-robot-id");
  assert(neighbour && neighbour !== "optimus");
  assert.equal(await tryKitchen.getAttribute("href"), `/kitchen/?robot=${encodeURIComponent(neighbour)}`);
  await selected.press("ArrowRight");
  assert.equal(await selected.getAttribute("data-robot-id"), "optimus");
  await tryKitchen.focus();
  await page.keyboard.press("Enter");
  await page.waitForURL((url) => url.pathname === "/kitchen/" && url.searchParams.get("robot") === "optimus");
  await page.waitForFunction(() => document.querySelector<HTMLSelectElement>("#archetype-select")?.value === "optimus");

  /* The library and the search page. */
  await page.goto("/plan/");
  assert((await page.locator('a[href^="/plan/"]').count()) >= 71);
  await page.goto("/search/?q=Cayley");
  const hit = page.locator("#results a").first();
  await hit.waitFor({ timeout: 20_000 });
  assert((await page.locator("#results mark").count()) > 0);
  await hit.click();
  await page.waitForURL((u) => /^\/plan\/.+/.test(u.pathname));
  const hash = decodeURIComponent(new URL(page.url()).hash.slice(1));
  if (hash) assert(await page.evaluate((id) => !!document.getElementById(id), hash), `No #${hash}`);
  await page.goto('/search/?q="jzqxvfjzqxvf"');
  await page.getByRole("status").filter({ hasText: /no (matching|sections)/i }).waitFor({ timeout: 20_000 });
  const missing = await page.goto("/no-such-page/");
  assert.equal(missing!.status(), 404);

  /* Headings step down one level at a time. */
  for (const path of ["/", "/plan/22/", "/plan/25/", "/plan/appendix-m/"]) {
    await page.goto(path);
    const skip = await page.evaluate(() => {
      let last = 0;
      for (const h of document.querySelectorAll("main h1, main h2, main h3, main h4, main h5, main h6")) {
        const n = Number(h.tagName[1]);
        if (last && n > last + 1) return `h${last} to h${n}: ${h.textContent}`;
        last = n;
      }
      return "";
    });
    assert.equal(skip, "", `${path} skips a heading level, ${skip}`);
  }

  /* Share cards. */
  for (const path of ["/", "/kitchen/", "/plan/", "/search/", "/plan/introduction/", "/plan/14/", "/plan/25/", "/plan/appendix-m/"]) {
    await page.goto(path);
    const meta = await page.evaluate(() =>
      Object.fromEntries(
        [...document.querySelectorAll<HTMLMetaElement>('meta[property^="og:"],meta[name^="twitter:"]')].map((m) => [
          m.getAttribute("property") ?? m.name,
          m.content,
        ]),
      ),
    );
    for (const key of ["og:title", "og:description", "og:image:alt", "twitter:title", "twitter:image:alt"])
      assert(meta[key], `${path} has no ${key}`);
    for (const [key, height] of [["og:image", 630], ["twitter:image", path === "/" ? 600 : 630]] as const) {
      const at = new URL(meta[key]!);
      assert(at.searchParams.get("v"), `${path} ${key} has no content hash`);
      const image = await page.evaluate(async (src) => {
        const r = await fetch(src);
        const blob = await r.blob();
        const bitmap = await createImageBitmap(blob);
        return { type: r.headers.get("content-type"), bytes: blob.size, w: bitmap.width, h: bitmap.height };
      }, at.pathname + at.search);
      assert.equal(image.type, "image/jpeg");
      assert(image.bytes > 20_000, `${path} ${key} is ${image.bytes} bytes`);
      assert.deepEqual([image.w, image.h], [1200, height], `${path} ${key}`);
    }
  }

  /* Phones: no sideways scrolling anywhere, no button of a .cta row cut off at the edge, the menu opens, and the
     reader has its dock. A section that clips its overflow hides a too-wide button row from the scrolling check. */
  const phone = watch(
    await browser.newPage({ baseURL: base, viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true }),
  );
  for (const path of ["/", "/plan/", "/plan/25/", "/plan/appendix-m/", "/search/"]) {
    await phone.goto(path);
    await phone.evaluate(() => document.fonts.ready);
    const end = await phone.evaluate(() => document.documentElement.scrollHeight);
    for (let y = 0; y < Math.min(end, 40_000); y += 2500) {
      await phone.evaluate((to) => scrollTo({ top: to, behavior: "instant" }), y);
      await phone.waitForTimeout(60);
    }
    assert((await overflow(phone)) <= 0, `${path} scrolls sideways by ${await overflow(phone)} px`);
    const cut = await phone.evaluate(() =>
      [...document.querySelectorAll<HTMLElement>(".cta .btn")]
        .filter((b) => {
          const r = b.getBoundingClientRect();
          return r.width > 0 && (r.left < -0.5 || r.right > innerWidth + 0.5);
        })
        .map((b) => b.textContent?.trim()),
    );
    assert.deepEqual(cut, [], `${path} cuts off ${cut.join(", ")}`);
    assert.equal(await phone.locator(".dock").isVisible(), path.startsWith("/plan/") && path !== "/plan/");
    await phone.evaluate(() => scrollTo({ top: 0, behavior: "instant" }));
    await phone.locator(".menu summary").click();
    assert(await phone.locator(".menu nav").isVisible());
  }
  await checkPhoneKitchen(phone);
  await phone.close();

  /* Interactive 3D Commissary Kitchen demo at /kitchen (and /kitchen/). */
  const modelRequests: string[] = [];
  page.context().on("request", (request) => {
    if (new URL(request.url()).pathname.startsWith("/kitchen/badas/")) modelRequests.push(request.url());
  });
  const kRes = await page.goto("/kitchen/");
  assert(kRes && kRes.status() < 400, `/kitchen returned ${kRes?.status()}`);
  const kitchenFailure=async(stage:string)=>{
    const state=await page.evaluate(()=>{
      const k=(window as any).__KITCHEN_DEMO__?.getStats?.();
      return k&&{renderer:k.renderer,error:k.error,checkpoint:k.checkpointStatus,tick:k.tick,meal:k.meal?.elapsedS,frames:k.fpvFrames,inferences:k.fpvInferences};
    });
    throw new Error(`${stage} at ${page.url()}: ${JSON.stringify(state)} ${errors.join(", ")}`);
  };
  // The service has to run at once. The model is a visitor's choice.
  await page.waitForFunction(() => {
    const k = (window as any).__KITCHEN_DEMO__?.getStats?.();
    if (k?.checkpointError || k?.error) throw new Error(k.checkpointError || k.error);
    return k?.renderReady && k.wmMode === "paused" && k.meal?.elapsedS > 3 && k.fpvFrames > 0;
  }, undefined, {timeout: 150_000}).catch(()=>kitchenFailure("Family service startup without BADAS"));
  assert.deepEqual(modelRequests, [], "The kitchen must not download BADAS unasked");
  await page.locator("#checkpoint-retry").click();
  await page.waitForFunction(() => {
    const k = (window as any).__KITCHEN_DEMO__?.getStats?.();
    if (k?.checkpointError || k?.error) throw new Error(k.checkpointError || k.error);
    return k?.wmMode === "webgpu";
  }, undefined, {timeout: 900_000}).catch(()=>kitchenFailure("Loading BADAS on request"));
  const service = await page.evaluate(() => (window as any).__KITCHEN_DEMO__.getStats());
  assert.deepEqual(service.robotArchetypes, ["optimus", "g1", "quad-arm"]);
  assert.deepEqual(service.meal.people.map((p: {volumes:number}) => p.volumes), [15, 15]);
  assert(service.meal.contactStats.staticSolids > 1000);
  await page.waitForFunction(() => !document.getElementById("world-kpis")!.hidden
    && document.getElementById("world-gap")!.textContent!.endsWith(" m"));
  for (const crew of ["human", "hybrid"]) {
    await page.locator("#meal-crew").selectOption(crew);
    const hud = await page.evaluate(() => {
      document.getElementById("meal-start")!.click();
      return {
        hidden: document.getElementById("world-kpis")!.hidden,
        status: document.getElementById("world-physics-status")!.textContent,
        step: document.getElementById("physics-step")!.textContent,
        readings: ["world-contact", "world-gap", "world-ttc", "world-tally"].map(id => {
          const el = document.getElementById(id)!;
          return [el.textContent, el.title];
        }),
      };
    });
    assert.equal(hud.hidden, true, crew);
    assert.equal(hud.status, crew === "human" ? "world physics" : "world starting");
    assert.equal(hud.step, "");
    assert.deepEqual(hud.readings, Array(4).fill(["—", ""]));
  }
  await page.waitForFunction(() => !document.getElementById("world-kpis")!.hidden
    && document.getElementById("world-gap")!.textContent!.endsWith(" m"));
  // Chrome may refuse a page its first WebGL context while the graphics process is busy. The kitchen has to ask again.
  await page.addInitScript(() => {
    if (!location.search.includes("scenario=patrol")) return;
    HTMLCanvasElement.prototype.getContext = new Proxy(HTMLCanvasElement.prototype.getContext, {
      apply(target, canvas, args) {
        // three.js asks for its own attributes first, then for any context at all to word its error.
        if (args[0] === "webgl2" && args[1] && !(window as any).refusedWebGl) { (window as any).refusedWebGl = true; return null; }
        return Reflect.apply(target, canvas, args);
      },
    });
  });
  await page.goto("/kitchen/?scenario=patrol&badas=webgpu");
  await page.waitForFunction(() => {
    const k = (window as any).__KITCHEN_DEMO__?.getStats?.();
    return k && k.assetLoaded && k.renderReady && k.tick > 15 && k.fpvFrames > 0 && k.fpvInferences > 0;
  }, undefined, { timeout: 240_000 }).catch(()=>kitchenFailure("Patrol camera startup"));
  assert.equal(await page.evaluate(() => (window as any).refusedWebGl), true);
  // Textures painted on the GPU can use up its memory before the 3D view exists.
  assert.equal(await page.evaluate(() => document.createElement("canvas").getContext("2d")!.getContextAttributes().willReadFrequently), true);
  const kStats0 = await page.evaluate(() => (window as any).__KITCHEN_DEMO__.getStats());
  const kPixels = await page.evaluate(async () => {
    const img = await (window as any).__KITCHEN_DEMO__.getMainCanvasPixels();
    let nonBlack = 0;
    for (let i = 0; i < img.data.length; i += 16) {
      if (img.data[i] > 12 || img.data[i + 1] > 12 || img.data[i + 2] > 12) nonBlack++;
    }
    return { width: img.width, height: img.height, nonBlack };
  });
  assert(kPixels.width > 100 && kPixels.nonBlack > 100, `Kitchen 3D canvas blank: ${JSON.stringify(kPixels)}`);
  // Robots give way to each other, so one may stand for a moment. Each still has to drive a metre: a jammed patrol cannot.
  await page.waitForFunction((from) => {
    const demo = (window as any).__KITCHEN_DEMO__, w = window as any;
    const driven = w.patrolDriven ??= new Map<string, { x: number; y: number; metres: number }>();
    const robots = demo.getLatestState().robots;
    for (const { id, pose_blender_m: { x, y } } of robots) {
      const r = driven.get(id) ?? { x, y, metres: 0 };
      driven.set(id, { x, y, metres: r.metres + Math.hypot(x - r.x, y - r.y) });
    }
    return demo.getStats().tick >= from + 40 && robots.every((r: any) => driven.get(r.id).metres > 1);
  }, kStats0.tick, { timeout: 150_000, polling: 100 }).catch(() => kitchenFailure("Patrol: a robot is stuck"));
  // A browser short of graphics memory may take the canvas's context and never give it back. The patrol goes on with a new one.
  const tickAtLoss = await page.evaluate(() => {
    document.querySelector<HTMLCanvasElement>("#viewport canvas")!.getContext("webgl2")!.getExtension("WEBGL_lose_context")!.loseContext();
    return (window as any).__KITCHEN_DEMO__.getStats().tick;
  });
  await page.waitForFunction((tick) => document.getElementById("stage-message")!.hidden
    && !document.querySelector<HTMLCanvasElement>("#viewport canvas")!.getContext("webgl2")!.isContextLost()
    && (window as any).__KITCHEN_DEMO__.getStats().tick > tick + 40, tickAtLoss, { timeout: 90_000, polling: 100 })
    .catch(() => kitchenFailure("Patrol: the kitchen did not come back after a lost graphics context"));
  const kState1 = await page.evaluate(() => (window as any).__KITCHEN_DEMO__.getLatestState());
  assert.equal(kState1.robots.length, 4);
  for (let i = 0; i < 4; i++) {
    const r1 = kState1.robots[i];
    assert.equal(r1.lie_control.cayley_admitted, true);
    assert(Number.isFinite(r1.lie_control.log_error_norm));
    assert(r1.mechanics.actuators.length >= 2, `${r1.id} has no actuators`);
  }
  const wmNow = await page.evaluate(() => (window as any).__KITCHEN_DEMO__.getLatestWm());
  assert.equal(wmNow?.model_source, "badas3-webgpu");
  assert.equal(wmNow.speed_source, "sensor");
  assert.equal(wmNow.latent_channels, 1408);
  assert.equal(wmNow.latent_summary.length, 16);
  assert.equal(wmNow.control_plan.length, 64);
  assert.match(wmNow.clip_blake3, /^[0-9a-f]{64}$/);
  assert.deepEqual(wmNow.candidate_trajectories.map((t: {points: unknown[]}) => t.points.length), [64,64,64,64,64,64]);
  const desktopBoxes = await page.evaluate(() => {
    const v = document.getElementById("viewport")?.getBoundingClientRect();
    const d = document.getElementById("pipeline-dock")?.getBoundingClientRect();
    const b = document.getElementById("causal-bridge-card")?.getBoundingClientRect();
    return v && d && b ? { vw: v.width, vRight: v.right, dLeft: d.left, dWidth: d.width, bHeight: b.height } : null;
  });
  assert(desktopBoxes && desktopBoxes.vw > 350 && desktopBoxes.dWidth >= 440 && desktopBoxes.dLeft >= desktopBoxes.vRight - 4 && desktopBoxes.bHeight > 20);
  const kitchenIds = await page.locator("#archetype-select option").evaluateAll((options) =>
    options.map((option) => option.getAttribute("value")).sort(),
  );
  assert.deepEqual(kitchenIds, landingIds, "Every landing-page robot must be selectable in the kitchen");

  // Swap focal body to landing-page Humanoid and spawn Tracked climber
  await page.locator("#archetype-select").selectOption("humanoid");
  await page.locator("#swap-archetype").click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().robotArchetypes?.includes("humanoid"), undefined, { timeout: 5_000 });
  await page.locator("#archetype-select").selectOption("tracked-flipper");
  await page.locator("#add-robot").click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().robotCount === 5, undefined, { timeout: 5_000 });

  await page.getByRole("button", { name: "Speed rack in aisle" }).click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().hazards?.speedrack_aisle === true, undefined, { timeout: 5_000 });
  await page.getByRole("button", { name: /Wet floor spill/ }).click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().hazards?.wet_floor === true, undefined, { timeout: 5_000 });
  await page.locator('[data-scenario="squeeze"]').click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().hazards?.speedrack_aisle === true, undefined, { timeout: 5_000 });
  await page.locator('[data-scenario="wet_skid"]').click();
  await page.waitForFunction(() => (window as any).__KITCHEN_DEMO__?.getStats?.().hazards?.wet_floor === true, undefined, { timeout: 5_000 });
  for (const [btnId, mode] of [
    ["#top-plan", "top"],
    ["#track", "track"],
    ["#inspect", "inspect"],
    ["#eye-pov", "eye"],
    ["#overview", "overview"],
  ] as const) {
    await page.locator(btnId).click();
    await page.waitForFunction((m) => (window as any).__KITCHEN_DEMO__?.getStats?.().viewMode === m, mode, { timeout: 5_000 });
  }
  const kStats1 = await page.evaluate(() => (window as any).__KITCHEN_DEMO__.getStats());
  assert(kStats1.fpvFrames > kStats0.fpvFrames || kStats1.tick > kStats0.tick);

  /* Without JavaScript the text is all there. */
  const plain = await browser.newContext({ javaScriptEnabled: false, baseURL: base });
  const text = await plain.newPage();
  await text.goto("/");
  assert((await text.locator("main").innerText()).length > 8000);
  assert(await text.locator('img[src*="/media/lineup"]').first().isVisible());
  await text.goto("/plan/25/");
  assert((await text.locator("main").innerText()).length > 50_000);
  await plain.close();

  assert.deepEqual(errors, []);
  console.log(`Verified ${ids.length} figures, the palette, search, share cards, headings and phone layout at ${base}`);
} finally {
  await browser.close();
}
