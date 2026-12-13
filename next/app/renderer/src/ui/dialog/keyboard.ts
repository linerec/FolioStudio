import type { KeyboardEvent } from 'react';

/** Select the first input on open and restore the previous focus on close. */
export function focusDialog(box: HTMLDivElement | null) {
  if (!box) return;
  const previous = document.activeElement;
  const first = box.querySelector<HTMLInputElement>('input:not([type=checkbox]):not([type=radio])');
  first?.focus();
  first?.select();
  return () => {
    const active = document.activeElement;
    if (previous instanceof HTMLElement && previous.isConnected && (active === document.body || box.contains(active))) {
      previous.focus({ preventScroll: true });
    }
  };
}

/** A field may consume a key before it reaches the form or a later status stage. */
export function handleDialogKey(event: KeyboardEvent<HTMLDivElement>, busy: boolean, close: () => void) {
  event.stopPropagation();
  if (event.key === 'Escape' && !busy) close();
}
