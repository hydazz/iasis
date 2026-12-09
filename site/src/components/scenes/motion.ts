export const clamp01 = (x: number) => Math.min(1, Math.max(0, x));

export const span = (t: number, from: number, to: number) => clamp01((t - from) / (to - from));

export const smooth = (x: number) => {
  const t = clamp01(x);
  return t * t * (3 - 2 * t);
};

export const springOut = (x: number) => {
  const t = clamp01(x) - 1;
  return 1 + t * t * (2.6 * t + 1.6);
};

export const mix = (a: number, b: number, t: number) => a + (b - a) * t;
