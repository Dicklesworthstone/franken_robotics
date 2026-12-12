import * as THREE from 'three';

/**
 * Render appearance as a pre-registered factor of the paired closed-loop study
 * (frob-kitchen-closed-loop-speed-appearance-sweeps-m3m5u). Each parameter is optional; with none given the kitchen
 * renders exactly as before. Ranges are declared here and refused outside them.
 *   appearance_light_scale   every light's intensity and the image-based lighting, as a multiple   [0.25, 4]
 *   appearance_kelvin        the lights' colour temperature [K]; 6500 K leaves their colour as authored [2700, 10000]
 *   appearance_exposure_ev   the tone mapper's exposure, in stops                                     [-2, 2]
 *   appearance_albedo_scale  every surface material's base colour, as a multiple (capped at white)  [0.5, 1.25]
 */
export const APPEARANCE_RANGES = {
  light_scale: [0.25, 4],
  kelvin: [2700, 10000],
  exposure_ev: [-2, 2],
  albedo_scale: [0.5, 1.25],
} as const;
export const REFERENCE_KELVIN = 6500;
export type Appearance = {light_scale: number; kelvin: number; exposure_ev: number; albedo_scale: number};
const DEFAULT: Appearance = {light_scale: 1, kelvin: REFERENCE_KELVIN, exposure_ev: 0, albedo_scale: 1};

/** The requested appearance, or null when the page should render as authored. */
export function appearanceSettings(query: URLSearchParams): Appearance | null {
  const out = {...DEFAULT};
  let any = false;
  for (const key of Object.keys(APPEARANCE_RANGES) as (keyof Appearance)[]) {
    const raw = query.get('appearance_' + key);
    if (raw === null) continue;
    const value = Number(raw), [lo, hi] = APPEARANCE_RANGES[key];
    if (!raw.trim() || !Number.isFinite(value) || value < lo || value > hi) {
      throw new Error(`appearance_${key} must be a number from ${lo} to ${hi}`);
    }
    out[key] = value;
    any = true;
  }
  return any && Object.keys(out).some(k => out[k as keyof Appearance] !== DEFAULT[k as keyof Appearance]) ? out : null;
}

function blackbody(kelvin: number): [number, number, number] {
  // Tanner Helland's fit to CIE 1964 blackbody sRGB, 1000-40000 K, channels in 0..1.
  const t = kelvin / 100;
  const r = t <= 66 ? 255 : 329.698727446 * (t - 60) ** -0.1332047592;
  const g = t <= 66 ? 99.4708025861 * Math.log(t) - 161.1195681661 : 288.1221695283 * (t - 60) ** -0.0755148492;
  const b = t >= 66 ? 255 : t <= 19 ? 0 : 138.5177312231 * Math.log(t - 10) - 305.0447927307;
  return [r, g, b].map(v => Math.min(255, Math.max(0, v)) / 255) as [number, number, number];
}

/** The per-channel tint that moves a light from the reference white to `kelvin`, brightest channel 1. */
export function kelvinTint(kelvin: number): [number, number, number] {
  const ref = blackbody(REFERENCE_KELVIN), at = blackbody(kelvin);
  const tint = at.map((v, i) => v / ref[i]!);
  const peak = Math.max(...tint);
  return tint.map(v => v / peak) as [number, number, number];
}

/** Lights and surface colours, once, after every body the episode shows has its materials. */
export function applySceneAppearance(scene: THREE.Object3D, a: Appearance) {
  const [r, g, b] = kelvinTint(a.kelvin);
  let lights = 0;
  const materials = new Set<THREE.Material>();
  scene.traverse(node => {
    const light = node as THREE.Light & {groundColor?: THREE.Color};
    if (light.isLight) {
      light.intensity *= a.light_scale;
      light.color.multiply(new THREE.Color(r, g, b));
      light.groundColor?.multiply(new THREE.Color(r, g, b));
      lights++;
    }
    const mesh = node as THREE.Mesh;
    if (!mesh.isMesh) return;
    for (const material of Array.isArray(mesh.material) ? mesh.material : [mesh.material]) {
      if (!material || materials.has(material)) continue;
      const color = (material as THREE.MeshStandardMaterial).color;
      if (!(color instanceof THREE.Color)) continue;
      materials.add(material);
      color.setRGB(Math.min(1, color.r * a.albedo_scale), Math.min(1, color.g * a.albedo_scale),
        Math.min(1, color.b * a.albedo_scale));
    }
  });
  return {lights, materials: materials.size};
}

/** Image-based lighting and exposure belong to the renderer's setup: apply after each new renderer is configured.
 * The environment is scaled from its unscaled value, so a renderer fallback that keeps it cannot scale it twice. */
export function applyViewAppearance(scene: THREE.Scene, renderer: {toneMappingExposure: number}, a: Appearance) {
  const mark = scene.userData as {appearanceEnvironment?: number; appearanceEnvironmentBase?: number};
  const base = mark.appearanceEnvironment === scene.environmentIntensity
    ? mark.appearanceEnvironmentBase! : scene.environmentIntensity;
  scene.environmentIntensity = base * a.light_scale;
  mark.appearanceEnvironmentBase = base;
  mark.appearanceEnvironment = scene.environmentIntensity;
  renderer.toneMappingExposure *= 2 ** a.exposure_ev;
}
