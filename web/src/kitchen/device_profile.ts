export type RendererRouteOption = 'webgpu' | 'webgl' | 'webgl2';

export interface KitchenDeviceInput {
  userAgent: string;
  platform?: string;
  maxTouchPoints?: number;
  saveData?: boolean;
  coarsePointer?: boolean;
  viewportWidth?: number;
  viewportHeight?: number;
}

export interface KitchenRuntimeProfile {
  /** Phone, tablet, iOS/iPadOS (including Request Desktop Website touch Macs), or compact coarse-pointer screen. */
  isMobile: boolean;
  /** Safari / WebKit engine (all iOS/iPadOS browsers plus macOS Safari). */
  isWebKit: boolean;
  /** Renderer route to request from `createKitchenRenderer`. */
  rendererRequest: RendererRouteOption;
  /** True when the on-device BADAS WebGPU download should wait for an explicit user tap. */
  deferBadas: boolean;
  /** Directional shadow map edge resolution in pixels. */
  shadowMapSize: number;
  /** Maximum canvas devicePixelRatio cap. */
  maxPixelRatio: number;
  /** Maximum texture anisotropy for procedural kitchen maps. */
  maxAnisotropy: number;
  /** True to overlay FrankenSim kitchen-web high-poly fixture models; false keeps the surveyed GLB fixtures directly. */
  useEquipmentTwin: boolean;
  /** True to load detailed MakeHuman staff skins with WebP textures; false uses the lightweight manifest chef GLBs. */
  useDetailedStaff: boolean;
  /** True to retain the WebGL drawing buffer across compositor presents. */
  preserveDrawingBuffer: boolean;
}

const VALID_RENDERERS = new Set<RendererRouteOption>(['webgpu', 'webgl', 'webgl2']);
const MOBILE_UA = /iPhone|iPad|iPod|Android|Mobile|Silk|Kindle|BlackBerry|Opera Mini|IEMobile/i;
const IOS_UA = /iPhone|iPad|iPod/i;
const NON_SAFARI_ENGINE = /Chrome|Chromium|CriOS|Edg|OPR|Firefox|FxiOS/i;

/**
 * Choose safe renderer, shadow, and checkpoint startup defaults for the current device and URL query.
 *
 * Desktop Chromium keeps the default FrankenThreeD facade (`webgl`) and loads BADAS unless Data Saver is on.
 * Mobile devices and WebKit/Safari default to stock Three.js WebGL2 (36 MB heap vs. FrankenThreeD's 1.1 GB
 * and 1,200+ Metal shadow pipeline compiles), and mobile devices defer the BADAS checkpoint
 * download until the user explicitly opts in or passes `?badas=webgpu` / `?evaluation=lockstep`.
 */
export function resolveKitchenProfile(input: KitchenDeviceInput, query: URLSearchParams): KitchenRuntimeProfile {
  const ua = input.userAgent ?? '';
  const touchPoints = input.maxTouchPoints ?? 0;
  // Desktop-site mode can expose a Mac UA and only one touch point. A mouse
  // paired with the phone can also make the primary pointer report "fine".
  const touchMac = (/Macintosh|Mac OS X/i.test(ua) || input.platform === 'MacIntel') && touchPoints > 0;
  const minViewport = Math.min(input.viewportWidth ?? Infinity, input.viewportHeight ?? Infinity);
  const coarseCompact = Boolean(input.coarsePointer) && minViewport <= 1024;
  const appleHandheld = IOS_UA.test(input.platform ?? '');
  const isMobile = MOBILE_UA.test(ua) || appleHandheld || touchMac || coarseCompact;

  const isIos = IOS_UA.test(ua) || appleHandheld || touchMac;
  const isSafariEngine = /AppleWebKit/i.test(ua) && !NON_SAFARI_ENGINE.test(ua);
  const isWebKit = isIos || isSafariEngine;

  const rawRenderer = query.get('renderer');
  const explicitRenderer =
    rawRenderer && VALID_RENDERERS.has(rawRenderer as RendererRouteOption)
      ? (rawRenderer as RendererRouteOption)
      : null;
  const rendererRequest: RendererRouteOption = explicitRenderer ?? (isMobile || isWebKit ? 'webgl2' : 'webgl');

  const evaluateLockstep = query.get('evaluation') === 'lockstep';
  const badasParam = (query.get('badas') ?? '').toLowerCase();
  const forceBadasOn = evaluateLockstep || badasParam === 'webgpu' || badasParam === 'fp32' || badasParam === 'on' || badasParam === '1' || badasParam === 'true';
  const forceBadasOff = !evaluateLockstep && (badasParam === 'off' || badasParam === 'pause' || badasParam === '0' || badasParam === 'false');
  const deferBadas = !forceBadasOn && (forceBadasOff || isMobile || input.saveData === true);

  const equipmentParam = (query.get('equipment') ?? '').toLowerCase();
  const useEquipmentTwin =
    equipmentParam === 'full' || equipmentParam === 'twin' || equipmentParam === '1' || equipmentParam === 'true'
      ? true
      : equipmentParam === 'lite' || equipmentParam === 'glb' || equipmentParam === '0' || equipmentParam === 'false'
        ? false
        : !isMobile;

  const staffParam = (query.get('staff') ?? '').toLowerCase();
  const useDetailedStaff =
    staffParam === 'detailed' || staffParam === 'full' || staffParam === '1' || staffParam === 'true'
      ? true
      : staffParam === 'lite' || staffParam === 'rig' || staffParam === '0' || staffParam === 'false'
        ? false
        : !isMobile;

  return {
    isMobile,
    isWebKit,
    rendererRequest,
    deferBadas,
    shadowMapSize: isMobile ? 1024 : 2048,
    maxPixelRatio: isMobile ? 1.25 : 1.5,
    maxAnisotropy: isMobile ? 4 : 8,
    useEquipmentTwin,
    useDetailedStaff,
    preserveDrawingBuffer: !isMobile,
  };
}

/** Read browser device signals safely in a window environment. */
export function detectKitchenDevice(): KitchenDeviceInput {
  const connection = typeof navigator !== 'undefined'
    ? (navigator as Navigator & {connection?: {saveData?: boolean}}).connection : undefined;
  return {
    saveData: connection?.saveData,
    userAgent: typeof navigator !== 'undefined' ? navigator.userAgent : '',
    platform: typeof navigator !== 'undefined' ? navigator.platform : '',
    maxTouchPoints: typeof navigator !== 'undefined' ? navigator.maxTouchPoints : 0,
    coarsePointer: typeof matchMedia === 'function' ? matchMedia('(pointer: coarse)').matches : false,
    viewportWidth: typeof window !== 'undefined' ? window.innerWidth : undefined,
    viewportHeight: typeof window !== 'undefined' ? window.innerHeight : undefined,
  };
}
