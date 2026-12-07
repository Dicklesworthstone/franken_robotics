import * as THREE from 'three';

export const FPV_SIZE = 256;
export const FPV_INTERVAL_MS = 100;

const choices = {
  webgpu: {label: 'FrankenThreeD WebGPURenderer', backend: 'WebGPU'},
  webgl: {label: 'FrankenThreeD WebGLRenderer', backend: 'WebGPU-backed'},
  webgl2: {label: 'Three.js WebGLRenderer', backend: 'WebGL2'},
};

async function findAdapter() {
  let timeout;
  try {
    const request = globalThis.navigator?.gpu?.requestAdapter({powerPreference: 'high-performance'});
    return request ? await Promise.race([
      request,
      new Promise(resolve => { timeout = setTimeout(() => resolve(null), 2000); }),
    ]) : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timeout);
  }
}

export async function createKitchenRenderer(host, scene, camera, requested, previousAttempts = [], prepareFixtureMaterials) {
  const attempts = [...previousAttempts];
  // Stock three.js draws the kitchen first. FrankenThreeD's renderers capture
  // and translate the whole scene again on every frame: on an M-series Mac in
  // Chrome they draw this kitchen at 2 to 4 frames a second where three.js
  // holds 60, with a 1.1 GB heap against 36 MB. They stay one query away
  // (?renderer=webgpu or ?renderer=webgl), and their 2.9 MB of modules and the
  // WebGPU adapter are only fetched when one of their routes is tried.
  const routes = requested === 'webgl2' ? ['webgl2']
    : requested === 'webgl' ? ['webgl', 'webgl2']
    : requested === 'webgpu' ? ['webgpu', 'webgl', 'webgl2']
    : ['webgl2', 'webgpu', 'webgl'];
  let adapter = null;
  let factories;
  let gpuThree;
  let f3dLoaded = false;
  async function loadFrankenThreeD() {
    if (f3dLoaded) return;
    f3dLoaded = true;
    adapter = await findAdapter();
    if (!adapter) {
      attempts.push('No WebGPU adapter for the FrankenThreeD renderers');
      return;
    }
    try {
      // Both r186 builds share three.core.js. The WebGPU namespace adds the
      // base Renderer and node libraries the FrankenThreeD factories use.
      [gpuThree, factories] = await Promise.all([
        import('/kitchen/vendor/three/build/three.webgpu.js'),
        import('/kitchen/f3d/three_renderer.mjs'),
      ]);
    } catch (error) {
      attempts.push(`FrankenThreeD modules: ${error.message}`);
    }
  }

  for (const route of routes) {
    if (route !== 'webgl2') await loadFrankenThreeD();
    if (route !== 'webgl2' && (!factories || !adapter)) continue;
    const {label, backend} = choices[route];
    let renderer;
    let target;
    let restoreFixtureMaterials;
    try {
      const config = {alpha: false, antialias: true};
      const gpu = {requestAdapter: async () => adapter};
      const f3dOptions = {
        gpu,
        maxBindings: 16384,
        maxDraws: 16384,
        // The service kitchen's 1,098 node programs hold 16.96 MB of unique WGSL (UTF-16), just over FrankenThreeD's
        // 16 MiB default. 64 MiB leaves room for the scene to grow while staying bounded.
        nodePrograms: {maxShaderBytes: 64 * 1024 * 1024},
        scene: {
          maxGeometries: 4096,
          maxInstanceMeshes: 1024,
          maxNodes: 32768,
        },
      };
      if (route === 'webgpu') {
        const WebGPURenderer = factories.createWebGPURendererClass(gpuThree, f3dOptions);
        renderer = new WebGPURenderer(config);
      } else if (route === 'webgl') {
        // The FrankenThreeD GL facade translates GL programs on a GPU device.
        // It also needs the GLSL shader libraries exported by the WebGL build.
        const WebGLRenderer = factories.createWebGLRendererClass({...THREE, ...gpuThree}, f3dOptions);
        renderer = new WebGLRenderer({...config, preserveDrawingBuffer: true});
      } else {
        renderer = new THREE.WebGLRenderer({...config, preserveDrawingBuffer: true});
      }
      await renderer.init?.();
      if (route === 'webgpu') restoreFixtureMaterials = prepareFixtureMaterials?.(renderer.library);
      renderer.shadowMap.enabled = true;
      renderer.shadowMap.type = THREE.PCFShadowMap;
      renderer.outputColorSpace = THREE.SRGBColorSpace;
      renderer.toneMapping = THREE.ACESFilmicToneMapping;
      renderer.toneMappingExposure = 0.82;
      renderer.domElement.setAttribute('aria-label', 'Interactive overhead view of the commissary kitchen');
      const resize = () => {
        const width = Math.max(1, host.clientWidth);
        const height = Math.max(1, host.clientHeight);
        const pixelRatio = Math.min(window.devicePixelRatio || 1, 1.5);
        if (renderer.getPixelRatio() !== pixelRatio) renderer.setPixelRatio(pixelRatio);
        renderer.setSize(width, height, false);
        camera.aspect = width / height;
        camera.updateProjectionMatrix();
      };
      const render = (view = camera) => renderer.isF3DRenderer
        ? renderer.renderAsync(scene, view)
        : renderer.render(scene, view);
      resize();
      await render();
      target = route === 'webgpu'
        ? new gpuThree.RenderTarget(FPV_SIZE, FPV_SIZE, {colorSpace: THREE.SRGBColorSpace})
        : new THREE.WebGLRenderTarget(FPV_SIZE, FPV_SIZE, {colorSpace: THREE.SRGBColorSpace});
      const fpvBuffer = new Uint8Array(FPV_SIZE * FPV_SIZE * 4);
      async function renderFpv(view) {
        renderer.setRenderTarget(target);
        try {
          await render(view);
          const readback = route === 'webgpu'
            ? renderer.readRenderTargetPixelsAsync(target, 0, 0, FPV_SIZE, FPV_SIZE)
            : renderer.readRenderTargetPixelsAsync(target, 0, 0, FPV_SIZE, FPV_SIZE, fpvBuffer);
          return {readback};
        } finally {
          renderer.setRenderTarget(null);
        }
      }
      host.replaceChildren(renderer.domElement);
      return {
        renderer, route, backend, label, attempts, render, resize, renderFpv,
        fpvBottomUp: route !== 'webgpu',
        dispose() {
          restoreFixtureMaterials?.();
          target.dispose();
          renderer.dispose();
        },
      };
    } catch (error) {
      restoreFixtureMaterials?.();
      target?.dispose();
      renderer?.dispose();
      attempts.push(`${label}: ${error.message}`);
      if (route === 'webgpu') adapter = await findAdapter();
    }
  }
  throw new Error(attempts.join(' · '));
}
