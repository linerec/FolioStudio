import type { Viewport } from '../../ui/docview-viewport';

export type SharedView = [number, number, number];

function geometry(vp: Viewport, page: number) {
  const view = vp.viewRef.current;
  const sheet = view?.querySelector<HTMLElement>(`.page[data-page="${page}"]`);
  if (!view || !sheet) return;
  const bounds = sheet.getBoundingClientRect(), frame = view.getBoundingClientRect();
  if (!bounds.width || !bounds.height) return;
  return { view, bounds, x: frame.left + view.clientWidth / 2, y: frame.top + view.clientHeight / 2 };
}

export function readSharedView(vp: Viewport, page: number): SharedView | undefined {
  const g = geometry(vp, page);
  if (g) return [(g.x - g.bounds.left) / g.bounds.width, (g.y - g.bounds.top) / g.bounds.height, Math.min(40, Math.max(0.03, vp.scale))];
}

export function centerSharedView(vp: Viewport, page: number, [fx, fy]: SharedView) {
  const g = geometry(vp, page);
  if (g) g.view.scrollBy(g.bounds.left + fx * g.bounds.width - g.x, g.bounds.top + fy * g.bounds.height - g.y);
}
