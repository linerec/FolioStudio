import type { Swatch } from '../../ui/swatchedit';

export type Stop = NonNullable<Swatch['stops']>[number];

export const defaultStops: Stop[] = [
  { color: 'Color/Paper', location: 0, midpoint: 50 },
  { color: 'Color/Black', location: 100, midpoint: 50 },
];

/** CSS preview shared by the gradient editor and the swatches list. */
export function ramp(stops: Stop[], swatches: Swatch[]) {
  const colors = stops.map(stop => {
    const swatch = swatches.find(color => color.id === stop.color);
    return `rgb(${swatch?.rgb.join(',') ?? '0,0,0'}) ${stop.location}%`;
  });
  return `linear-gradient(90deg, ${colors.join(',')})`;
}
