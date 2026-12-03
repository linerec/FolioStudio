import type { KeyboardEvent } from 'react';

/** Opening a different dialog focuses and selects its first non-toggle input. */
export function focusFirstDialogInput(box: HTMLDivElement | null) {
  const first = box?.querySelector<HTMLInputElement>('input:not([type=checkbox]):not([type=radio])');
  first?.focus();
  first?.select();
}

/** A field may consume a key before it reaches the form or a later status stage. */
export function handleDialogKey(event: KeyboardEvent<HTMLDivElement>, busy: boolean, close: () => void) {
  event.stopPropagation();
  if (event.key === 'Escape' && !busy) close();
}
