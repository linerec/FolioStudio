/** Round a displayed number to at most the requested decimal places, with zero shown as "0". */
export function trimNumber(value: number, decimals: number): string {
  const factor = 10 ** decimals;
  const rounded = Math.round(value * factor) / factor;
  return String(Object.is(rounded, -0) ? 0 : rounded);
}
