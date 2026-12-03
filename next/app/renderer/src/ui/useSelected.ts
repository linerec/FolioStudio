import { useEffect, useState } from 'react';
import type { ItemInfo } from '../inspect';
import { findItem, type SelEntry } from './overlay';
import type { PanelCtx } from './panels';

/** Resolve the first selection again when the page's items arrive or change. */
export function useSelected({ store, selection }: Pick<PanelCtx, 'store' | 'selection'>): { item: ItemInfo; entry: SelEntry } | null {
  const [, tick] = useState(0);
  useEffect(() => store.subscribe(() => tick(n => n + 1)), [store]);
  const entry = selection[0];
  if (!entry) return null;
  const found = findItem(store.peek(entry.page), entry.id);
  return found ? { item: found.item, entry } : null;
}
