/** Check the actual kitchen renderer against unmodified FrankenThreeD shadow and readback semantics. */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";

const { chromium } = createRequire(
  new URL("../../web/package.json", import.meta.url),
)("playwright-core");
const root = resolve(import.meta.dir, "../../web/static");
const html =
  `<link rel="icon" href="data:,"><style>#view{width:256px;height:256px}</style><div id="view"></div>
<script type="importmap">{"imports":{"three":"/kitchen/vendor/three/build/three.module.js","three/webgpu":"/kitchen/vendor/three/build/three.webgpu.js","three/tsl":"/kitchen/vendor/three/build/three.tsl.js"}}</script>`;
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const path = new URL(req.url).pathname;
    if (path === "/") {
      return new Response(html, { headers: { "content-type": "text/html" } });
    }
    const file = resolve(root, "." + path);
    if (!file.startsWith(root + sep) || !await Bun.file(file).exists()) {
      return new Response(null, { status: 404 });
    }
    return new Response(Bun.file(file));
  },
});
let browser;
try {
  browser = await chromium.launch({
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
  const page = await browser.newPage({ viewport: { width: 256, height: 256 } });
  const errors: string[] = [];
  page.on("pageerror", (e: Error) => errors.push(e.message));
  page.on("console", (m: { type(): string; text(): string }) => {
    if (m.type() === "error") errors.push(m.text());
  });
  await page.goto(server.url.href);
  const evidence = await page.evaluate(async () => {
    const T = await import("three");
    const G = await import("three/webgpu");
    const { createWebGPURendererClass } = await import(
      "/kitchen/f3d/three_renderer.mjs"
    );
    const { createKitchenRenderer, FPV_SIZE } = await import(
      "/kitchen/f3d_renderer.mjs"
    );
    const host = document.querySelector("#view");
    async function capture(reference: boolean) {
      const scene = new T.Scene();
      const floor = new T.Mesh(
        new T.BoxGeometry(12, 0.1, 12),
        new G.MeshStandardNodeMaterial({ color: 0xcccccc }),
      );
      floor.receiveShadow = true;
      const caster = new T.Mesh(
        new T.BoxGeometry(0.8, 0.6, 0.9),
        new G.MeshStandardNodeMaterial(),
      );
      caster.position.set(2.5, 2.1, 0);
      caster.castShadow = true;
      caster.layers.set(1);
      const key = new T.DirectionalLight(0xffffff, 3);
      key.position.set(6, 7, 1);
      key.shadow.mapSize.set(512, 512);
      key.castShadow = true;
      scene.add(
        caster,
        floor,
        key,
        key.target,
        new T.AmbientLight(0xffffff, 0.2),
      );
      const camera = new T.PerspectiveCamera(32, 1, 0.1, 20);
      camera.position.set(0, 6, 0);
      camera.up.set(0, 0, -1);
      camera.lookAt(0, 0, 0);
      let view, direct, target;
      try {
        if (reference) {
          const Vanilla = createWebGPURendererClass(G);
          direct = new Vanilla({ alpha: false, antialias: true });
          await direct.init();
          direct.shadowMap.enabled = true;
          direct.shadowMap.type = T.PCFShadowMap;
          direct.outputColorSpace = T.SRGBColorSpace;
          direct.toneMapping = T.ACESFilmicToneMapping;
          direct.toneMappingExposure = 0.82;
          direct.setSize(FPV_SIZE, FPV_SIZE, false);
          await direct.renderAsync(scene, camera);
          target = new G.RenderTarget(FPV_SIZE, FPV_SIZE, {
            colorSpace: T.SRGBColorSpace,
          });
        } else {
          view = await createKitchenRenderer(host, scene, camera, "webgpu");
          if (view.route !== "webgpu") {
            throw new Error(view.attempts.join(" · "));
          }
        }
        const eyes: Uint8Array[] = [];
        for (const z of [-0.7, 0.7]) {
          caster.position.z = z;
          for (const withCaster of [false, true]) {
            if (withCaster) camera.layers.enable(1);
            else camera.layers.disable(1);
            // ShadowNode updates once per camera per renderer animation frame. These are
            // successive physical exposures, each after the source clock has advanced.
            const renderer = direct ?? view.renderer,
              previous = renderer.info.frame;
            for (let waits = 0; renderer.info.frame === previous; waits++) {
              if (waits === 30) {
                throw new Error("The source renderer animation clock stalled");
              }
              await new Promise(requestAnimationFrame);
            }
            if (reference) {
              direct.setRenderTarget(target);
              await direct.renderAsync(scene, camera);
              eyes.push(
                new Uint8Array(
                  await direct.readRenderTargetPixelsAsync(
                    target,
                    0,
                    0,
                    FPV_SIZE,
                    FPV_SIZE,
                  ),
                ),
              );
              direct.setRenderTarget(null);
            } else {
              eyes.push(
                new Uint8Array(await (await view.renderFpv(camera)).readback),
              );
            }
          }
        }
        return eyes;
      } finally {
        view?.dispose();
        target?.dispose();
        direct?.dispose();
        floor.geometry.dispose();
        floor.material.dispose();
        caster.geometry.dispose();
        caster.material.dispose();
        key.dispose();
      }
    }
    const expected = await capture(true), actual = await capture(false);
    // The WebGPU-backed GL facade records PMREM through the WebGL API.
    const scene = new T.Scene(),
      camera = new T.PerspectiveCamera(45, 1, 0.1, 20);
    camera.position.z = 3;
    scene.background = new T.Color(0x123456);
    const mesh = new T.Mesh(
      new T.SphereGeometry(0.8, 16, 12),
      new T.MeshStandardMaterial({ color: 0xda3c19 }),
    );
    const key = new T.DirectionalLight(0xffffff, 3);
    key.position.set(1.5, 2, 3);
    scene.add(mesh, key);
    const facade = await createKitchenRenderer(host, scene, camera, "webgl");
    let facadeCenter, facadeCorner;
    try {
      if (facade.route !== "webgl") {
        throw new Error(facade.attempts.join(" · "));
      }
      const pixels = await (await facade.renderFpv(camera)).readback;
      const middle = (FPV_SIZE + 1) * (FPV_SIZE / 2) * 4;
      facadeCenter = Array.from(pixels.slice(middle, middle + 3));
      facadeCorner = Array.from(pixels.slice(0, 3));
    } finally {
      facade.dispose();
      mesh.geometry.dispose();
      mesh.material.dispose();
      key.dispose();
    }
    function changedPixels(a: Uint8Array, b: Uint8Array) {
      if (a.length !== FPV_SIZE * FPV_SIZE * 4 || b.length !== a.length) {
        throw new Error("Invalid RGBA frame size");
      }
      let changed = 0;
      for (let i = 0; i < a.length; i += 4) {
        if (
          a[i] !== b[i] || a[i + 1] !== b[i + 1] || a[i + 2] !== b[i + 2] ||
          a[i + 3] !== b[i + 3]
        ) changed++;
      }
      return changed;
    }
    return {
      referenceDifferences: expected.map((eye, i) =>
        changedPixels(eye, actual[i])
      ),
      motionWithCaster: changedPixels(actual[1], actual[3]),
      motionWithoutCaster: changedPixels(actual[0], actual[2]),
      visibleShadow: changedPixels(actual[0], actual[1]),
      facadeCenter,
      facadeCorner,
    };
  });
  console.log(JSON.stringify(evidence));
  assert.deepEqual(errors, []);
  assert(
    evidence.facadeCenter[0] > evidence.facadeCenter[2] &&
      evidence.facadeCorner[2] > evidence.facadeCorner[0],
    "The WebGPU-backed GL facade must return the red lit object and blue background",
  );
  assert.deepEqual(
    evidence.referenceDifferences,
    [0, 0, 0, 0],
    "Both layer masks and shadow poses must match every RGBA byte",
  );
  assert(
    evidence.motionWithCaster > 150,
    "Moving an off-camera solid must move its visible shadow in the sensor",
  );
  assert(
    evidence.visibleShadow > 150,
    "An eligible off-camera solid must darken the floor in the sensor",
  );
  assert.equal(
    evidence.motionWithoutCaster,
    0,
    "An excluded layer must have no effect on the sensor",
  );
} finally {
  await browser?.close();
  await server.stop(true);
}
