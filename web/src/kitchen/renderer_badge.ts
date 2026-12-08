export function rendererBadge(label: string, fps: number, simRate: number): string {
  const rate = fps > 0 && fps < 1 ? fps.toPrecision(1) : fps.toFixed(0);
  return `${label} · ${rate} fps · ${simRate.toFixed(2)}× clock`;
}
