// Only mounted page canvases accept a hint. Their intersection observer still owns visibility.
export const pageJumpHints = new WeakMap<Element, () => void>();

export async function hintPageJump(view: HTMLElement, page: Element) {
  const hint = pageJumpHints.get(page);
  if (!hint) return;
  try {
    const { header } = await window.folio.request({ cmd: 'performanceProfile' });
    if (!header.ok || !['standard', 'high'].includes(header.active?.profile) || !view.contains(page)) return;
    if (pageJumpHints.get(page) !== hint) return;
    const box = page.getBoundingClientRect(), clip = view.getBoundingClientRect();
    if (Math.min(box.bottom, clip.bottom) > Math.max(box.top, clip.top)
        && Math.min(box.right, clip.right) > Math.max(box.left, clip.left)) {
      hint();
    }
  } catch { /* The intersection observer handles the page when the engine is unavailable. */ }
}
