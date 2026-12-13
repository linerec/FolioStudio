import type { RenderQueue } from '../engine';

/** Check for a scroll when a thumbnail finishes, while the next requests can still be reordered. */
export function linkThumbnailPriority(queue: RenderQueue) {
  let list: Element | null = null;
  let lastTop = 0;
  let checking = false;
  return (canvas: HTMLCanvasElement) => {
    if (!list?.isConnected) list = canvas.closest('.lk-list');
    if (!list || checking || list.scrollTop === lastTop) return;
    lastTop = list.scrollTop;
    checking = true;
    const current = list;
    void window.folio.request({ cmd: 'performanceProfile' }).then(({ header }) => {
      if (!current.isConnected || !header.ok || !['low', 'standard', 'high'].includes(header.active?.profile)) return;
      lastTop = current.scrollTop;
      const view = current.getBoundingClientRect();
      queue.prioritizeRegions(owner => {
        if (!(owner instanceof Element) || !current.contains(owner)) return false;
        const bounds = owner.getBoundingClientRect();
        return bounds.bottom > view.top && bounds.top < view.bottom;
      });
    }).catch(() => { /* keep the original request order */ }).finally(() => { checking = false; });
  };
}
