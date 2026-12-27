import { describe, expect, test } from 'bun:test';
import { resolveKitchenProfile, type KitchenDeviceInput } from './kitchen/device_profile';

const CHROME_DESKTOP: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36',
  platform: 'MacIntel',
  maxTouchPoints: 0,
  coarsePointer: false,
  viewportWidth: 1440,
  viewportHeight: 900,
};

const IPHONE_SAFARI: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1',
  platform: 'iPhone',
  maxTouchPoints: 5,
  coarsePointer: true,
  viewportWidth: 440,
  viewportHeight: 956,
};

const IPHONE_DESKTOP_MODE: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15',
  platform: 'MacIntel',
  maxTouchPoints: 5,
  coarsePointer: true,
  viewportWidth: 980,
  viewportHeight: 1700,
};

const IPHONE_CHROME: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/145.0.0.0 Mobile/15E148 Safari/604.1',
  platform: 'iPhone',
  maxTouchPoints: 5,
  coarsePointer: true,
  viewportWidth: 440,
  viewportHeight: 956,
};

const MACOS_SAFARI: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15',
  platform: 'MacIntel',
  maxTouchPoints: 0,
  coarsePointer: false,
  viewportWidth: 1440,
  viewportHeight: 900,
};

const ANDROID_CHROME: KitchenDeviceInput = {
  userAgent: 'Mozilla/5.0 (Linux; Android 16; Pixel 10 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Mobile Safari/537.36',
  platform: 'Linux armv8l',
  maxTouchPoints: 5,
  coarsePointer: true,
  viewportWidth: 412,
  viewportHeight: 915,
};

const PLAYWRIGHT_PHONE: KitchenDeviceInput = {
  userAgent: CHROME_DESKTOP.userAgent,
  platform: 'MacIntel',
  maxTouchPoints: 1,
  coarsePointer: true,
  viewportWidth: 390,
  viewportHeight: 844,
};

describe('kitchen device runtime profile', () => {
  test('keeps desktop-site iPhones on the lightweight path even with a fine primary pointer', () => {
    for (const signals of [{maxTouchPoints: 1}, {platform: 'iPhone'}]) {
      const profile = resolveKitchenProfile({...CHROME_DESKTOP, ...signals}, new URLSearchParams());
      expect(profile.isMobile).toBe(true);
      expect(profile.rendererRequest).toBe('webgl2');
      expect(profile.deferBadas).toBe(true);
      expect(profile.useEquipmentTwin).toBe(false);
      expect(profile.useDetailedStaff).toBe(false);
    }
  });

  test('defaults interactive desktop Chromium to stock WebGL2 without BADAS, and keeps lockstep on FrankenThreeD', () => {
    const profile = resolveKitchenProfile(CHROME_DESKTOP, new URLSearchParams());
    expect(profile).toEqual({
      isMobile: false,
      isWebKit: false,
      rendererRequest: 'webgl2',
      deferBadas: true,
      shadowMapSize: 2048,
      maxPixelRatio: 1.5,
      maxAnisotropy: 8,
      useEquipmentTwin: true,
      useDetailedStaff: true,
      preserveDrawingBuffer: true,
    });
    const lockstep = resolveKitchenProfile(CHROME_DESKTOP, new URLSearchParams('evaluation=lockstep'));
    expect(lockstep.rendererRequest).toBe('webgl');
    expect(lockstep.deferBadas).toBe(false);
    const explicitF3d = resolveKitchenProfile(CHROME_DESKTOP, new URLSearchParams('renderer=webgl'));
    expect(explicitF3d.rendererRequest).toBe('webgl');
  });

  test('never downloads BADAS unasked, on any device, and loads it when the address asks for it', () => {
    for (const device of [CHROME_DESKTOP, MACOS_SAFARI, IPHONE_SAFARI, IPHONE_DESKTOP_MODE, ANDROID_CHROME]) {
      for (const query of ['', 'badas=off', 'scenario=patrol', 'robot=g1&menu=minestrone', 'renderer=webgpu']) {
        expect(resolveKitchenProfile(device, new URLSearchParams(query)).deferBadas).toBe(true);
      }
      for (const query of ['badas=webgpu', 'badas=fp32', 'badas=on', 'evaluation=lockstep', 'evaluation=lockstep&badas=off']) {
        expect(resolveKitchenProfile(device, new URLSearchParams(query)).deferBadas).toBe(false);
      }
    }
  });

  test('routes iPhone Safari, iPhone Request Desktop Website, Chrome iOS, Android, and Playwright phone to WebGL2 with deferred BADAS', () => {
    for (const device of [IPHONE_SAFARI, IPHONE_DESKTOP_MODE, IPHONE_CHROME, ANDROID_CHROME, PLAYWRIGHT_PHONE]) {
      const profile = resolveKitchenProfile(device, new URLSearchParams());
      expect(profile.isMobile).toBe(true);
      expect(profile.rendererRequest).toBe('webgl2');
      expect(profile.deferBadas).toBe(true);
      expect(profile.shadowMapSize).toBe(1024);
      expect(profile.maxPixelRatio).toBe(1.25);
      expect(profile.maxAnisotropy).toBe(4);
      expect(profile.useEquipmentTwin).toBe(false);
      expect(profile.useDetailedStaff).toBe(false);
      expect(profile.preserveDrawingBuffer).toBe(false);
    }
    expect(resolveKitchenProfile(IPHONE_SAFARI, new URLSearchParams()).isWebKit).toBe(true);
    expect(resolveKitchenProfile(IPHONE_DESKTOP_MODE, new URLSearchParams()).isWebKit).toBe(true);
    expect(resolveKitchenProfile(IPHONE_CHROME, new URLSearchParams()).isWebKit).toBe(true);
    expect(resolveKitchenProfile(ANDROID_CHROME, new URLSearchParams()).isWebKit).toBe(false);
  });

  test('routes desktop macOS Safari to WebGL2 without marking it mobile', () => {
    const profile = resolveKitchenProfile(MACOS_SAFARI, new URLSearchParams());
    expect(profile.isMobile).toBe(false);
    expect(profile.isWebKit).toBe(true);
    expect(profile.rendererRequest).toBe('webgl2');
    expect(profile.deferBadas).toBe(true);
    expect(profile.shadowMapSize).toBe(2048);
    expect(profile.useEquipmentTwin).toBe(true);
    expect(profile.useDetailedStaff).toBe(true);
    expect(profile.preserveDrawingBuffer).toBe(true);
  });

  test('honors explicit renderer, badas, equipment, staff, and evaluation query overrides', () => {
    const forced = resolveKitchenProfile(
      IPHONE_SAFARI,
      new URLSearchParams('renderer=webgpu&badas=webgpu&equipment=full&staff=detailed'),
    );
    expect(forced.rendererRequest).toBe('webgpu');
    expect(forced.deferBadas).toBe(false);
    expect(forced.useEquipmentTwin).toBe(true);
    expect(forced.useDetailedStaff).toBe(true);

    const desktopLite = resolveKitchenProfile(
      CHROME_DESKTOP,
      new URLSearchParams('equipment=lite&staff=lite'),
    );
    expect(desktopLite.useEquipmentTwin).toBe(false);
    expect(desktopLite.useDetailedStaff).toBe(false);

    const lockstep = resolveKitchenProfile(
      IPHONE_SAFARI,
      new URLSearchParams('evaluation=lockstep'),
    );
    expect(lockstep.deferBadas).toBe(false);
    expect(resolveKitchenProfile(IPHONE_SAFARI, new URLSearchParams('badas=fp32')).deferBadas).toBe(false);

    const desktopPaused = resolveKitchenProfile(
      CHROME_DESKTOP,
      new URLSearchParams('badas=off&renderer=webgl2'),
    );
    expect(desktopPaused.rendererRequest).toBe('webgl2');
    expect(desktopPaused.deferBadas).toBe(true);
  });
});
