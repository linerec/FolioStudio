// Placement and screen-space hit testing for the bracket handles of a text path.
import { apply, type ItemInfo, type Matrix } from '../../inspect';

type Handle = { at: number; point: [number, number]; tangent: [number, number] };
export type BracketHandles = { start: Handle; end: Handle; center: Handle; above: number; below: number; closed: boolean; flipped: boolean; length: number };
export type BracketKind = 'start' | 'end' | 'center';
/** What a page draws: the handles of the selected text path (`dragging`: the one in the pointer's hand). */
export type BracketView = { id: string; handles: BracketHandles; dragging: BracketKind | null };

// Grab tolerances in screen pixels. Only the line extents scale with the page.
const LINE_ZONE = 3.5;
const TICK_ZONE = { lateral: 3.5, up: 14, down: 3 };
const BASE_ZONE = { lateral: 7, up: 3 };

/** A direction of the item's own coordinates in page pixels (unit length). */
function mapDirection(m: Matrix, d: [number, number]): [number, number] {
  const x = m[0] * d[0] + m[2] * d[1], y = m[1] * d[0] + m[3] * d[1], n = Math.hypot(x, y) || 1;
  return [x / n, y / n];
}

/** Where a bracket stands on the page (points) and the unit direction of the path and of "above" (the left of travel on screen: `(t.y, -t.x)`). */
export function placeBracket(it: ItemInfo, h: Handle): { p: [number, number]; t: [number, number]; n: [number, number] } {
  const t = mapDirection(it.transform, h.tangent);
  return { p: apply(it.transform, h.point[0], h.point[1]), t, n: [t[1], -t[0]] };
}

/** Whether the screen point `q` (px, page-relative) is on the bracket `which` of `view` at scale `s` (px per point). */
export function hitBracket(it: ItemInfo, view: BracketHandles, q: [number, number], s: number): BracketKind | null {
  const test = (which: BracketKind) => {
    const h = view[which];
    const { p, t, n } = placeBracket(it, h);
    const dx = q[0] - p[0] * s, dy = q[1] - p[1] * s;
    const along = dx * t[0] + dy * t[1], up = dx * n[0] + dy * n[1];
    if (which === 'center') {
      return (Math.abs(along) <= TICK_ZONE.lateral && up <= TICK_ZONE.up && up >= -TICK_ZONE.down) || (Math.abs(along) <= BASE_ZONE.lateral && Math.abs(up) <= BASE_ZONE.up);
    }
    return Math.abs(along) <= LINE_ZONE && up <= view.above * s + 1 && up >= -view.below * s - 1;
  };
  return (['start', 'end', 'center'] as const).find(test) ?? null;
}
