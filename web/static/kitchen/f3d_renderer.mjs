import * as THREE from 'three';

export const FPV_SIZE = 256;
export const FPV_INTERVAL_MS = 100;

const choices = {
  webgpu: {label: 'FrankenThreeD WebGPURenderer', backend: 'WebGPU'},
  webgl: {label: 'FrankenThreeD WebGLRenderer', backend: 'WebGPU-backed'},
  webgl2: {label: 'Three.js WebGLRenderer', backend: 'WebGL2'},
};

async function findAdapter(waitMs) {
  let timeout;
  try {
    const request = globalThis.navigator?.gpu?.requestAdapter({powerPreference: 'high-performance'});
    return request ? await Promise.race([
      request,
      new Promise(resolve => { timeout = setTimeout(() => resolve(null), waitMs); }),
    ]) : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timeout);
  }
}

// FrankenThreeD retains immutable draw data until submission. In the fitted kitchen the stock
// nested directional shadow (34 MB) and overview (54 MB) exceed its 64 MiB pending budget together.
// Submit the same r186 shadow map first, with the eye's original layer selection and current casters.
function prepareKitchenShadows(three, renderer, scene) {
  const owners = [];
  scene.traverse(light => {
    if (light.isDirectionalLight && light.castShadow && !light.shadow.shadowNode) {
      const node = new three.ShadowNode(light);
      light.shadow.shadowNode = node;
      owners.push({light, node});
    }
  });
  return {
    async render(camera, reuseShadow) {
      // The first source render constructs each selected light's map and shadow material.
      const active = owners.filter(({light, node}) => renderer.shadowMap.enabled && light.visible &&
        light.castShadow && light.layers.test(camera.layers) && (light.shadow.autoUpdate || light.shadow.needsUpdate) && node.shadowMap);
      if (!active.length) return renderer.renderAsync(scene, camera);
      if (scene.matrixWorldAutoUpdate) scene.updateMatrixWorld();
      const updates = active.map(({light}) => ({auto: light.shadow.autoUpdate, needed: light.shadow.needsUpdate}));
      try {
        for (const [i, {light, node}] of active.entries()) {
          if (reuseShadow) {
            // Native ShadowNode reads the per-light flag again during the color draw.
            light.shadow.autoUpdate = false;
            continue;
          }
          // r186 restores the public render state only when capturing the nested draw succeeds.
          const state = three.RendererUtils.saveRendererAndSceneState(renderer, scene);
          const layers = light.shadow.camera.layers.mask, name = scene.name;
          const depthVersion = node.shadowMap.depthTexture.version;
          try {
            node.updateShadow({renderer, scene, camera});
          } catch (error) {
            light.shadow.camera.layers.mask = layers;
            scene.name = name;
            three.RendererUtils.restoreRendererAndSceneState(renderer, scene, state);
            throw error;
          }
          await renderer.waitForGPU();
          // The light owns its override and reuses its compiled opaque and cutout programs
          // across exposures. ShadowNode.dispose() releases it with the light map.
          if (node.shadowMap.depthTexture.version === depthVersion) updates[i].needed = false;
          light.shadow.autoUpdate = false;
          light.shadow.needsUpdate = false;
        }
        await renderer.renderAsync(scene, camera);
      } finally {
        active.forEach(({light}, i) => {
          light.shadow.autoUpdate = updates[i].auto;
          light.shadow.needsUpdate = updates[i].needed;
        });
      }
    },
    dispose() {
      for (const {light, node} of owners) {
        if (light.shadow.shadowNode === node) light.shadow.shadowNode = null;
        const target = node.shadowMap;
        node.dispose();
        if (light.shadow.map === target) light.shadow.map = null;
      }
    },
  };
}

export async function createKitchenRenderer(
  host,
  scene,
  camera,
  requested,
  previousAttempts = [],
  prepareFixtureMaterials,
  options = {},
) {
  const attempts = [...previousAttempts];
  const maxPixelRatio = options.maxPixelRatio ?? 1.5;
  const preserveDrawingBuffer = options.preserveDrawingBuffer ?? true;
  const powerPreference = options.isMobile ? 'default' : 'high-performance';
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
  // A cold Metal adapter can take more than two seconds while the fitted room loads.
  const adapterWaitMs = requested === 'webgpu' || requested === 'webgl' ? 10000 : 2000;
  async function loadFrankenThreeD() {
    if (f3dLoaded) return;
    f3dLoaded = true;
    adapter = await findAdapter(adapterWaitMs);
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
    let shadows;
    let handleContextLost;
    let handleContextRestored;
    try {
      const config = {alpha: false, antialias: true, reversedDepthBuffer: true};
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
        // The cold fitted kitchen and its robot eye reach 142 MiB in one geometry
        // bridge, then release the cold buffers. Leave room for additional bodies.
        f3dOptions.scene.maxGeometryBytes = 192 * 1024 * 1024;
        // The family opening samples more than 128 MiB of robot and staff textures.
        f3dOptions.scene.texture = {maxTextureBytes: 192 * 1024 * 1024};
        const WebGPURenderer = factories.createWebGPURendererClass(gpuThree, f3dOptions);
        renderer = new WebGPURenderer(config);
      } else if (route === 'webgl') {
        // The FrankenThreeD GL facade translates GL programs on a GPU device.
        // It also needs the GLSL shader libraries exported by the WebGL build.
        const WebGLRenderer = factories.createWebGLRendererClass({
          ...THREE, ...gpuThree, PMREMGenerator: THREE.PMREMGenerator,
        }, f3dOptions);
        renderer = new WebGLRenderer({...config, preserveDrawingBuffer: true});
      } else {
        renderer = new THREE.WebGLRenderer({...config, preserveDrawingBuffer, powerPreference});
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
        const pixelRatio = Math.min(window.devicePixelRatio || 1, maxPixelRatio);
        if (renderer.getPixelRatio() !== pixelRatio) renderer.setPixelRatio(pixelRatio);
        renderer.setSize(width, height, false);
        camera.aspect = width / height;
        camera.updateProjectionMatrix();
      };
      // Let the caller attach its final scene environment (e.g., PMREM RoomEnvironment) before Frame 0
      // so WebGL2 compiles every material program once instead of recompiling the whole scene on rAF #1.
      options.onBeforeFirstRender?.(renderer, route);
      let contextLost = false;
      let previousEye;
      handleContextLost = event => {
        event.preventDefault();
        contextLost = true;
        previousEye = undefined;
        options.onContextLost?.();
      };
      handleContextRestored = () => {
        contextLost = false;
        previousEye = undefined;
        options.onContextRestored?.(renderer, route);
      };
      if (route === 'webgl2') {
        renderer.domElement.addEventListener('webglcontextlost', handleContextLost, false);
        renderer.domElement.addEventListener('webglcontextrestored', handleContextRestored, false);
      }
      if (route === 'webgpu') shadows = prepareKitchenShadows(gpuThree, renderer, scene);
      const renderScene = (view, reuseShadow) => shadows ? shadows.render(view, reuseShadow) : renderer.isF3DRenderer
        ? renderer.renderAsync(scene, view)
        : renderer.render(scene, view);
      const reversed = renderer.reversedDepthBuffer === true || renderer.capabilities?.reversedDepthBuffer === true;
      const isGl = route === 'webgl' || route === 'webgl2';
      const eyeFrustum = new THREE.Frustum(), eyeMatrix = new THREE.Matrix4();
      const preparedSkinIndices = new WeakSet();
      const draw = async (view, reuseShadow = false) => {
        // The same onboard camera survives a renderer change. Stock GL only sets its reversed flag when enabling it.
        if (route === 'webgl2' && (view.coordinateSystem !== THREE.WebGLCoordinateSystem || view.reversedDepth !== reversed)) {
          view.coordinateSystem = THREE.WebGLCoordinateSystem;
          view._reversedDepth = reversed;
          view.updateProjectionMatrix();
        }
        const eyesOnly = isGl && reuseShadow;
        if (!reversed && !eyesOnly && route !== 'webgpu') return renderScene(view, reuseShadow);
        const offscreen = [];
        if (eyesOnly) {
          view.updateWorldMatrix(true, false);
          eyeFrustum.setFromProjectionMatrix(eyeMatrix.multiplyMatrices(view.projectionMatrix, view.matrixWorldInverse),
            view.coordinateSystem, view.reversedDepth);
        }
        // The pinned GL renderers reverse slope bias themselves. Native WebGPU takes both biases verbatim.
        // Read the current materials: new staff, swapped cabinet readouts and meal props can arrive mid-shift.
        const biased = new Set();
        const collect = material => { if (material?.polygonOffset) biased.add(material); };
        scene.traverseVisible(node => {
          if (route === 'webgpu' && node.isSkinnedMesh) {
            const joints = node.geometry.getAttribute('skinIndex');
            if (joints && !preparedSkinIndices.has(joints)) {
              // r186 widens unsigned joint IDs during its native upload. Give both
              // the shadow and color bridges that representation on their first draw.
              if (!joints.isInterleavedBufferAttribute && !joints.normalized &&
                  (joints.array instanceof Uint16Array || joints.array instanceof Uint8Array)) {
                joints.array = new Uint32Array(joints.array);
              }
              preparedSkinIndices.add(joints);
            }
          }
          if (eyesOnly && node.userData.posedStaffSphere && !eyeFrustum.intersectsSphere(node.userData.posedStaffSphere)) {
            offscreen.push(node);
          }
          if (reversed) {
            if (Array.isArray(node.material)) node.material.forEach(collect);
            else collect(node.material);
          }
        });
        function changeDepthDirection() {
          for (const material of biased) {
            material.polygonOffsetUnits = -material.polygonOffsetUnits;
            if (route === 'webgpu') material.polygonOffsetFactor = -material.polygonOffsetFactor;
          }
        }
        changeDepthDirection();
        // The checked map contains both cooks' shadows. Keep off-camera skin out
        // of this color pass without disturbing the ordering of visible alpha surfaces.
        for (const node of offscreen) node.visible = false;
        try { return await renderScene(view, reuseShadow); }
        finally {
          for (const node of offscreen) node.visible = true;
          changeDepthDirection();
        }
      };
      const materialRenderHook = material => material && material.onBeforeRender !== THREE.Material.prototype.onBeforeRender;
      function shadowExposure(tick, mask, overviewMask) {
        const lights = [];
        let shareable = true;
        scene.traverseVisible(object => {
          if (!shareable) return;
          // A scene, drawable or material callback can move a light or caster for
          // this view. Even a receiver's color callback can change the next shadow.
          if (object.isLOD || object.onBeforeRender !== THREE.Object3D.prototype.onBeforeRender ||
              object.onAfterRender !== THREE.Object3D.prototype.onAfterRender ||
              (Array.isArray(object.material) ? object.material.some(materialRenderHook) : materialRenderHook(object.material))) {
            shareable = false;
            return;
          }
          if (!object.castShadow) return;
          if (object.isLight && !object.isDirectionalLight) shareable = false;
          if (object.onBeforeShadow !== THREE.Object3D.prototype.onBeforeShadow ||
              object.onAfterShadow !== THREE.Object3D.prototype.onAfterShadow) shareable = false;
          if (overviewMask !== undefined) {
            // A PCF directional map uses the light's frustum. Only layer
            // selection of a caster or a shadow light can distinguish these views.
            const selected = (object.layers.mask & mask) !== 0;
            if (selected !== ((object.layers.mask & overviewMask) !== 0)) shareable = false;
            if (!selected) return;
            if (object.isDirectionalLight && (!object.shadow.autoUpdate || !object.shadow.map)) shareable = false;
          }
          if (object.isDirectionalLight) lights.push(object);
        });
        return shareable && lights.length ? {tick, mask, type: renderer.shadowMap.type, lights} : undefined;
      }
      const render = async (view = camera, nextExposure) => {
        if (contextLost) return;
        previousEye = undefined;
        await draw(view);
        const map = renderer.shadowMap;
        if (isGl && nextExposure && Number.isSafeInteger(nextExposure.tick) && nextExposure.tick >= 0 &&
            map.enabled && map.autoUpdate && !map.needsUpdate && map.type === THREE.PCFShadowMap) {
          previousEye = shadowExposure(nextExposure.tick, nextExposure.camera.layers.mask, view.layers.mask);
        }
      };
      resize();
      await render();
      const targetOptions = {colorSpace: THREE.SRGBColorSpace};
      if (reversed) targetOptions.depthTexture = new THREE.DepthTexture(FPV_SIZE, FPV_SIZE, THREE.FloatType);
      target = route === 'webgpu'
        ? new gpuThree.RenderTarget(FPV_SIZE, FPV_SIZE, targetOptions)
        : new THREE.WebGLRenderTarget(FPV_SIZE, FPV_SIZE, targetOptions);
      const eyeBuffers = new WeakMap();
      async function renderFpv(view, exposureTick, sensor = view) {
        if (contextLost) return {readback: Promise.resolve(null)};
        const map = renderer.shadowMap, mask = view.layers.mask;
        const samePose = Number.isSafeInteger(exposureTick) && exposureTick >= 0 && map.enabled &&
          (route === 'webgpu' || isGl && map.autoUpdate);
        // captureCrew holds one accepted scene pose across its eyes. A directional
        // map sees the light's frustum and the eye's layer mask, not its viewpoint.
        const reuse = samePose && !map.needsUpdate && previousEye?.tick === exposureTick &&
          previousEye.mask === mask && previousEye.type === map.type &&
          previousEye.lights.every(light => !light.shadow.needsUpdate);
        const previous = previousEye;
        previousEye = undefined;
        renderer.setRenderTarget(target);
        try {
          const holdFacadeMap = reuse && isGl;
          if (holdFacadeMap) map.autoUpdate = false;
          try { await draw(view, reuse); }
          finally { if (holdFacadeMap) map.autoUpdate = true; }
          if (reuse) previousEye = previous;
          else if (samePose) previousEye = shadowExposure(exposureTick, mask);
          let buffer;
          if (route !== 'webgpu') {
            // A pending GL read writes into the supplied array. Give each sensor
            // its own destination even when several exposures use the same camera object.
            buffer = eyeBuffers.get(sensor);
            if (!buffer) {
              buffer = new Uint8Array(FPV_SIZE * FPV_SIZE * 4);
              eyeBuffers.set(sensor, buffer);
            }
          }
          const readback = buffer
            ? renderer.readRenderTargetPixelsAsync(target, 0, 0, FPV_SIZE, FPV_SIZE, buffer)
            : renderer.readRenderTargetPixelsAsync(target, 0, 0, FPV_SIZE, FPV_SIZE);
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
          if (route === 'webgl2') {
            renderer.domElement.removeEventListener('webglcontextlost', handleContextLost, false);
            renderer.domElement.removeEventListener('webglcontextrestored', handleContextRestored, false);
          }
          restoreFixtureMaterials?.();
          shadows?.dispose();
          target.dispose();
          renderer.dispose();
        },
      };
    } catch (error) {
      if (route === 'webgl2' && renderer?.domElement && handleContextLost && handleContextRestored) {
        renderer.domElement.removeEventListener('webglcontextlost', handleContextLost, false);
        renderer.domElement.removeEventListener('webglcontextrestored', handleContextRestored, false);
      }
      restoreFixtureMaterials?.();
      shadows?.dispose();
      target?.dispose();
      renderer?.dispose();
      attempts.push(`${label}: ${error.message}`);
      if (route === 'webgpu') adapter = await findAdapter(adapterWaitMs);
    }
  }
  throw new Error(attempts.join(' · '));
}
