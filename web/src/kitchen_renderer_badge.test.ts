import {expect, test} from 'bun:test';
import {rendererBadge} from './kitchen/renderer_badge';

test('zero and positive sub-one render rates remain distinct on the kitchen badge', () => {
  expect(rendererBadge('WebGPU', 0, 0)).toBe('WebGPU · 0 fps · 0.00× clock');
  expect(rendererBadge('WebGPU', 0.4, 0.05)).toBe('WebGPU · 0.4 fps · 0.05× clock');
  expect(rendererBadge('WebGPU', 0.038, 0.004)).toBe('WebGPU · 0.04 fps · 0.00× clock');
});

test('ordinary render rates retain their whole-frame readout and clock scale', () => {
  expect(rendererBadge('WebGL2', 1, 0.12)).toBe('WebGL2 · 1 fps · 0.12× clock');
  expect(rendererBadge('WebGL2', 59.86, 1.004)).toBe('WebGL2 · 60 fps · 1.00× clock');
});
