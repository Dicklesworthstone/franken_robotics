/** Check the actual kitchen renderer against unmodified FrankenThreeD shadow and readback semantics. */
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";

const { chromium } = createRequire(
  new URL("../../web/package.json", import.meta.url),
)("playwright-core");
const root = resolve(import.meta.dir, "../../web/static");
const materials = await Bun.build({
  entrypoints: [resolve(root, "../src/kitchen/fixture_materials.ts")],
  target: "browser",
  external: ["three"],
});
if (!materials.success) {
  throw new AggregateError(
    materials.logs,
    "Cannot build the kitchen material adapter",
  );
}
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
    if (path === "/materials.js") {
      return new Response(materials.outputs[0], {
        headers: { "content-type": "text/javascript" },
      });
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
      ...(process.platform === "darwin" ? ["--use-gl=angle", "--use-angle=metal"] : []),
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
    const { fixtureMaterialSetup } = await import("/materials.js");
    const { createWebGLRendererClass, createWebGPURendererClass } =
      await import(
        "/kitchen/f3d/three_renderer.mjs"
      );
    const { createKitchenRenderer, FPV_SIZE } = await import(
      "/kitchen/f3d_renderer.mjs"
    );
    const host = document.querySelector("#view");
    async function capture(
      reference: boolean,
      route: "webgpu" | "webgl" = "webgpu",
    ) {
      const scene = new T.Scene();
      const floor = new T.Mesh(
        new T.BoxGeometry(12, 0.1, 12),
        new T.MeshStandardMaterial({ color: 0xcccccc }),
      );
      floor.receiveShadow = true;
      const caster = new T.Mesh(
        new T.BoxGeometry(0.8, 0.6, 0.9),
        new T.MeshStandardMaterial(),
      );
      caster.position.set(2.5, 2.1, 0);
      caster.castShadow = true;
      caster.layers.set(1);
      // These fixtures have identical shader features and different texture uniforms.
      // A shared graph must sample each fixture's own texture.
      const swatches = [[0xee, 0x20, 0x18], [0x15, 0x30, 0xe2]].map(
        (rgb, i) => {
          const map = new T.DataTexture(new Uint8Array([...rgb, 255]), 1, 1);
          map.colorSpace = T.SRGBColorSpace;
          map.needsUpdate = true;
          const mesh = new T.Mesh(
            new T.BoxGeometry(0.45, 0.2, 0.45),
            new T.MeshStandardMaterial({ map }),
          );
          mesh.position.set(i === 0 ? -0.8 : 0.8, 0.15, -1.1);
          mesh.receiveShadow = true;
          scene.add(mesh);
          return mesh;
        },
      );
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
      const alphaMap = new T.DataTexture(
        new Uint8Array([255, 255, 255, 64, 255, 255, 255, 255]),
        2,
        1,
      );
      alphaMap.needsUpdate = true;
      let view, direct, target, reusedShadowMaps = 0, nativeShadowDraws = 0;
      const overrideLifetime = { duringCapture: 0, onDispose: 0 };
      let disposing = false;
      try {
        if (reference) {
          const Vanilla = route === "webgpu"
            ? createWebGPURendererClass(G)
            : createWebGLRendererClass({
              ...T,
              ...G,
              PMREMGenerator: T.PMREMGenerator,
            });
          direct = new Vanilla({ alpha: false, antialias: true, reversedDepthBuffer: true });
          await direct.init();
          direct.shadowMap.enabled = true;
          direct.shadowMap.type = T.PCFShadowMap;
          direct.outputColorSpace = T.SRGBColorSpace;
          direct.toneMapping = T.ACESFilmicToneMapping;
          direct.toneMappingExposure = 0.82;
          direct.setSize(FPV_SIZE, FPV_SIZE, false);
          await direct.renderAsync(scene, camera);
          const Target = route === "webgpu"
            ? G.RenderTarget
            : T.WebGLRenderTarget;
          target = new Target(FPV_SIZE, FPV_SIZE, {
            colorSpace: T.SRGBColorSpace,
            depthTexture: new T.DepthTexture(FPV_SIZE, FPV_SIZE, T.FloatType),
          });
        } else {
          view = await createKitchenRenderer(
            host,
            scene,
            camera,
            route,
            [],
            fixtureMaterialSetup([scene]),
          );
          if (view.route !== route) {
            throw new Error(view.attempts.join(" · "));
          }
          if (
            route === "webgpu" &&
            swatches.some((m) =>
              !Object.hasOwn(m.material, "customProgramCacheKey")
            )
          ) throw new Error("Fixture program sharing was not exercised");
          if (route === "webgl") {
            const render = view.renderer.renderAsync.bind(view.renderer);
            view.renderer.renderAsync = (...args: unknown[]) => {
              if (!view.renderer.shadowMap.autoUpdate) reusedShadowMaps++;
              return render(...args);
            };
          } else {
            const selectTarget = view.renderer.setRenderTarget.bind(
              view.renderer,
            );
            view.renderer.setRenderTarget = (
              target: unknown,
              ...args: unknown[]
            ) => {
              if (target === key.shadow.shadowNode.shadowMap) {
                nativeShadowDraws++;
              }
              return selectTarget(target, ...args);
            };
          }
        }
        const expose = async (tick?: number) => {
          // ShadowNode updates once per camera per renderer animation frame. These are
          // successive physical exposures, each after the source clock has advanced.
          const renderer = direct ?? view.renderer,
            previous = renderer.info.frame;
          for (
            let waits = 0;
            route === "webgpu" && renderer.info.frame === previous;
            waits++
          ) {
            if (waits === 30) {
              throw new Error("The source renderer animation clock stalled");
            }
            await new Promise(requestAnimationFrame);
          }
          if (!reference) {
            const before = nativeShadowDraws;
            const pixels = new Uint8Array(
              await (await view.renderFpv(camera, tick)).readback,
            );
            if (
              route === "webgpu" && tick !== undefined &&
              nativeShadowDraws === before
            ) reusedShadowMaps++;
            return pixels;
          }
          direct.setRenderTarget(target);
          try {
            await direct.renderAsync(scene, camera);
            return new Uint8Array(
              await direct.readRenderTargetPixelsAsync(
                target,
                0,
                0,
                FPV_SIZE,
                FPV_SIZE,
                ...(route === "webgl"
                  ? [new Uint8Array(FPV_SIZE * FPV_SIZE * 4)]
                  : []),
              ),
            );
          } finally {
            direct.setRenderTarget(null);
          }
        };
        const eyes: Uint8Array[] = [];
        for (const z of [-0.7, 0.7]) {
          caster.position.z = z;
          for (const withCaster of [false, true]) {
            if (withCaster) camera.layers.enable(1);
            else camera.layers.disable(1);
            eyes.push(await expose());
            if (!reference && route === "webgpu" && eyes.length === 1) {
              key.shadow.shadowNode.getShadowMaterial().addEventListener(
                "dispose",
                () => {
                  if (disposing) overrideLifetime.onDispose++;
                  else overrideLifetime.duringCapture++;
                },
              );
            }
          }
        }
        caster.material.map = alphaMap;
        caster.material.needsUpdate = true;
        for (const threshold of [0.125, 0.75, 0.125]) {
          caster.material.alphaTest = threshold;
          eyes.push(await expose());
        }
        // Two onboard cameras see different color projections of the same light map.
        eyes.push(await expose(80));
        camera.position.set(-0.6, 5.6, 0.3);
        camera.lookAt(0, 0, 0);
        eyes.push(await expose(80));
        camera.layers.disable(1);
        eyes.push(await expose(80));
        camera.layers.enable(1);
        eyes.push(await expose(80));
        // A focal render may have replaced the map even if the physics tick was held.
        const overview = camera.clone();
        overview.layers.disable(1);
        if (reference) await direct.renderAsync(scene, overview);
        else await view.render(overview);
        eyes.push(await expose(80));
        caster.position.z -= 1;
        caster.rotation.y = 0.7;
        eyes.push(await expose(81));
        key.position.x -= 2.5;
        key.shadow.needsUpdate = true;
        eyes.push(await expose(81));
        const originalReuses = reusedShadowMaps;
        const overviewEyes: Uint8Array[] = [], overviewReuses: number[] = [];
        const callbackGroups: {frames: Uint8Array[]; reuses: number; before: number; after: number; color: number}[] = [];
        let unhookedEye;
        if (route === "webgl") {
          // The overview shows the guide layer. The eye shows the interior layer.
          overview.layers.set(0);
          overview.layers.enable(1);
          camera.layers.set(0);
          camera.layers.enable(2);
          swatches[0].layers.set(1);
          async function afterOverview(layer: number, casts: boolean, update?: "map" | "light" | "next-tick") {
            const tick = 100 + overviewEyes.length;
            caster.layers.set(layer);
            caster.castShadow = casts;
            if (reference) await direct.renderAsync(scene, overview);
            else await view.render(overview, { tick, camera });
            if (update === "map") (direct ?? view.renderer).shadowMap.needsUpdate = true;
            if (update === "light") key.shadow.needsUpdate = true;
            const before = reusedShadowMaps;
            overviewEyes.push(await expose(update === "next-tick" ? tick + 1 : tick));
            overviewReuses.push(reusedShadowMaps - before);
          }
          await afterOverview(0, true);
          await afterOverview(2, true);
          await afterOverview(2, false);
          await afterOverview(0, true, "map");
          await afterOverview(0, true, "light");
          await afterOverview(0, true, "next-tick");
          const keyX = key.position.x;
          const copy = document.createElement("canvas");
          copy.width = copy.height = FPV_SIZE;
          const pixels = copy.getContext("2d", {willReadFrequently: true})!;
          for (const kind of ["eye-shadow", "object", "material"]) {
            caster.layers.set(kind === "eye-shadow" ? 2 : 0);
            caster.material.alphaTest = 0.125;
            key.position.x = keyX;
            let before = 0, after = 0, color = 0;
            if (kind === "eye-shadow") {
              // The second and third exposures still need their own shadow callbacks.
              caster.onBeforeShadow = (_r, _o, eye, _s, _g, depth) => {
                before++;
                depth.alphaTest = eye.position.x > 0 ? 0.75 : 0.125;
              };
              caster.onAfterShadow = () => { after++; };
            } else {
              // A receiver's object or material callback can move the lamp
              // after this pass and affect the next shadow.
              const moveLight = (_r: unknown, _s: unknown, eye: {position: {x: number}}) => {
                color++;
                key.position.x = keyX + 2 * eye.position.x;
                key.updateMatrixWorld(true);
              };
              if (kind === "object") floor.onBeforeRender = moveLight;
              else floor.material.onBeforeRender = moveLight;
            }
            const tick = 200 + callbackGroups.length, initial = reusedShadowMaps;
            if (reference) await direct.renderAsync(scene, overview);
            else await view.render(overview, {tick, camera});
            pixels.drawImage((direct ?? view.renderer).domElement, 0, 0, FPV_SIZE, FPV_SIZE);
            const frames = [new Uint8Array(pixels.getImageData(0, 0, FPV_SIZE, FPV_SIZE).data)];
            for (const x of [-0.7, 0.15, 0.7]) {
              camera.position.set(x, 5.6, 0.3);
              camera.lookAt(0, 0, 0);
              frames.push(await expose(tick));
            }
            callbackGroups.push({frames, reuses: reusedShadowMaps - initial, before, after, color});
            caster.onBeforeShadow = T.Object3D.prototype.onBeforeShadow;
            caster.onAfterShadow = T.Object3D.prototype.onAfterShadow;
            floor.onBeforeRender = T.Object3D.prototype.onBeforeRender;
            floor.material.onBeforeRender = T.Material.prototype.onBeforeRender;
            if (kind === "eye-shadow") unhookedEye = await expose();
          }
        }
        return { eyes, reusedShadowMaps: originalReuses, overrideLifetime, overviewEyes, overviewReuses, callbackGroups, unhookedEye };
      } finally {
        disposing = true;
        view?.dispose();
        target?.dispose();
        direct?.dispose();
        floor.geometry.dispose();
        alphaMap.dispose();
        floor.material.dispose();
        caster.geometry.dispose();
        caster.material.dispose();
        for (const swatch of swatches) {
          swatch.material.map.dispose();
          swatch.material.dispose();
          swatch.geometry.dispose();
        }
        key.dispose();
      }
    }
    async function fittedSurfaces(route: "webgpu" | "webgl" | "webgl2", reuseGpuCamera = false) {
      const scene = new T.Scene(), eye = new T.PerspectiveCamera(76, 1, .04, 45);
      if (reuseGpuCamera) {
        eye.coordinateSystem = T.WebGPUCoordinateSystem;
        eye._reversedDepth = true;
        eye.updateProjectionMatrix();
      }
      const steel = new T.Mesh(new T.PlaneGeometry(8, 8), new T.MeshBasicMaterial({color: 0x284ddc}));
      steel.position.z = -20;
      steel.renderOrder = 2; // Last draw is the housing behind its inset display.
      scene.add(steel);
      const view = await createKitchenRenderer(host, scene, eye, route);
      const face = new T.Mesh(steel.geometry, new T.MeshBasicMaterial({color: 0xe62a18}));
      face.position.copy(steel.position);
      face.renderOrder = 1;
      scene.add(face); // Working instrument faces and meal tools arrive after renderer initialization.
      const center = async () => {
        const pixels = await (await view.renderFpv(eye)).readback;
        const i = (FPV_SIZE + 1) * (FPV_SIZE / 2) * 4;
        return Array.from(pixels.slice(i, i + 3)) as number[];
      };
      try {
        if (view.route !== route) throw new Error(view.attempts.join(" · "));
        const reversed = view.renderer.reversedDepthBuffer === true || view.renderer.capabilities?.reversedDepthBuffer === true;
        face.material.polygonOffset = true;
        face.material.polygonOffsetUnits = -4;
        const faceOn = await center();
        face.material.polygonOffsetUnits = 0;
        face.material.polygonOffsetFactor = -.05;
        steel.rotation.x = face.rotation.x = 1.2;
        const grazing = await center();
        const restored = face.material.polygonOffsetFactor === -.05 && face.material.polygonOffsetUnits === 0;
        steel.rotation.x = face.rotation.x = 0;
        face.material.polygonOffset = false;
        face.position.z = steel.position.z + .00025;
        const raised = await center();
        face.position.z = steel.position.z - .00025;
        const recessed = await center();
        return {route, reversed, faceOn, grazing, raised, recessed, restored, cameraReversed:eye.reversedDepth};
      } finally {
        view.dispose();
        steel.geometry.dispose();
        steel.material.dispose();
        face.material.dispose();
      }
    }
    const surfaces = [];
    for (const route of ["webgpu", "webgl", "webgl2"] as const) surfaces.push(await fittedSurfaces(route));
    const context = WebGL2RenderingContext.prototype, extension = context.getExtension;
    let ordinaryDepth;
    try {
      context.getExtension = function(name) { return name === "EXT_clip_control" ? null : extension.call(this, name); };
      ordinaryDepth = await fittedSurfaces("webgl2", true);
    } finally { context.getExtension = extension; }
    const { eyes: expected } = await capture(true),
      { eyes: actual, overrideLifetime, reusedShadowMaps: nativeReused } =
        await capture(false);
    const glReference = await capture(true, "webgl"),
      gl = await capture(false, "webgl");
    let redPixels = 0, bluePixels = 0;
    for (let p = 0; p < actual[0].length; p += 4) {
      if (actual[0][p] > 2 * actual[0][p + 2]) redPixels++;
      if (actual[0][p + 2] > 2 * actual[0][p]) bluePixels++;
    }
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
      surfaces,
      ordinaryDepth,
      referenceDifferences: expected.map((eye, i) =>
        changedPixels(eye, actual[i])
      ),
      glDifferences: glReference.eyes.map((eye, i) =>
        changedPixels(eye, gl.eyes[i])
      ),
      glReused: gl.reusedShadowMaps,
      overviewReuses: gl.overviewReuses,
      overviewDifferences: glReference.overviewEyes.map((frame, i) => changedPixels(frame, gl.overviewEyes[i])),
      interiorShadowPixels: changedPixels(gl.overviewEyes[1], gl.overviewEyes[2]),
      callbackGroups: gl.callbackGroups.map(({frames, ...counts}, i) => ({...counts,
        differences: frames.map((frame, j) => changedPixels(frame, glReference.callbackGroups[i].frames[j]))})),
      callbackShadowPixels: changedPixels(gl.callbackGroups[0].frames[3], gl.unhookedEye),
      nativeReused,
      overrideLifetime,
      changedView: changedPixels(gl.eyes[7], gl.eyes[8]),
      changedLayer: changedPixels(gl.eyes[8], gl.eyes[9]),
      restoredEyeAfterOverview: changedPixels(gl.eyes[10], gl.eyes[11]),
      movedSolid: changedPixels(gl.eyes[11], gl.eyes[12]),
      movedLight: changedPixels(gl.eyes[12], gl.eyes[13]),
      motionWithCaster: changedPixels(actual[1], actual[3]),
      motionWithoutCaster: changedPixels(actual[0], actual[2]),
      visibleShadow: changedPixels(actual[0], actual[1]),
      alphaCutout: changedPixels(actual[4], actual[5]),
      restoredAlpha: changedPixels(actual[4], actual[6]),
      redPixels,
      bluePixels,
      facadeCenter,
      facadeCorner,
    };
  });
  console.log(JSON.stringify(evidence));
  assert.deepEqual(errors, []);
  assert.equal(evidence.ordinaryDepth.reversed, false);
  assert.equal(evidence.ordinaryDepth.cameraReversed, false);
  assert(evidence.ordinaryDepth.faceOn[0]! > 2 * evidence.ordinaryDepth.faceOn[2]!, "A GL fallback must preserve the inset display");
  for (const {route, reversed, faceOn, grazing, raised, recessed, restored} of evidence.surfaces) {
    assert(reversed && restored, route + " must preserve the authored material across reversed-depth draws");
    for (const rgb of [faceOn, grazing, raised]) assert(rgb[0]! > 2 * rgb[2]!, route + " lost the instrument face");
    assert(recessed[2]! > 2 * recessed[0]!, route + " drew a recessed instrument through the steel");
  }
  assert.deepEqual(
    evidence.overrideLifetime,
    { duringCapture: 0, onDispose: 1 },
    "The native light must own its shadow override across captures and release it on teardown",
  );
  assert.deepEqual(
    evidence.glDifferences,
    Array(14).fill(0),
    "Every facade eye must match its source render",
  );
  assert.equal(
    evidence.glReused,
    1,
    "Only the second same-tick, same-layer onboard eye may reuse the light map",
  );
  assert.deepEqual(evidence.overviewReuses, [1, 0, 1, 0, 0, 0],
    "Only matching caster layers and an unchanged, accepted exposure may reuse the overview map");
  assert.deepEqual(evidence.overviewDifferences, Array(6).fill(0),
    "Every overview-to-eye exposure must match the unmodified facade");
  assert(evidence.interiorShadowPixels > 100, "The eye-only caster must change light on its receiver");
  assert.deepEqual(evidence.callbackGroups, [
    {reuses: 0, before: 3, after: 3, color: 0, differences: [0, 0, 0, 0]},
    {reuses: 0, before: 0, after: 0, color: 4, differences: [0, 0, 0, 0]},
    {reuses: 0, before: 0, after: 0, color: 4, differences: [0, 0, 0, 0]},
  ], "All four views must keep their source pixels and invoke every selected callback");
  assert(evidence.callbackShadowPixels > 100, "A camera-dependent depth callback must change the final eye's real shadow");
  assert.equal(
    evidence.nativeReused,
    1,
    "Only the second native eye may skip its directional shadow draw",
  );
  assert(
    evidence.changedView > 150 && evidence.changedLayer > 150,
    "Both camera projection and occlusion must remain visible",
  );
  assert.equal(
    evidence.restoredEyeAfterOverview,
    0,
    "An overview layer must not leak into the next onboard frame",
  );
  assert(
    evidence.movedSolid > 150 && evidence.movedLight > 150,
    "A moving solid and an updated light must cast fresh shadows",
  );
  assert(
    evidence.redPixels > 500 && evidence.bluePixels > 500,
    "Both fixture textures must retain their own color",
  );
  assert(
    evidence.facadeCenter[0] > evidence.facadeCenter[2] &&
      evidence.facadeCorner[2] > evidence.facadeCorner[0],
    "The WebGPU-backed GL facade must return the red lit object and blue background",
  );
  assert.deepEqual(
    evidence.referenceDifferences,
    Array(14).fill(0),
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
  assert(evidence.alphaCutout > 150, "A cutout must open a hole in the shadow");
  assert.equal(
    evidence.restoredAlpha,
    0,
    "Restoring the alpha threshold must restore the original shadow",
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
