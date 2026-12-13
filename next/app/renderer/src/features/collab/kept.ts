// Frames of a working copy that hold part of a text thread kept with the rest in the host
// document (design 16-23). Their thread links are locked; their outer ports say where the rest is.
import { tr } from '../../i18n';
import type { KeptThread } from './api';

type Edge = { previous: boolean; next: boolean };
let frames = new Map<string, Edge>();

export function setKeptFrames(rows: KeptThread[]) {
  const next = new Map<string, Edge>();
  for (const row of rows) row.frames.forEach((id, i) => next.set(id, {
    previous: i === 0 && !!row.before,
    next: i === row.frames.length - 1 && !!row.after,
  }));
  frames = next;
}

/** Whether frame `id` is a kept-thread frame (its links cannot change). */
export function keptFrame(id: string | null | undefined): boolean {
  return !!id && frames.has(id);
}

/** The tooltip of a kept-thread frame's port, or '' for any other port. */
export function keptPortTip(id: string, port: 'in' | 'out'): string {
  const edge = frames.get(id);
  if (port === 'in' && edge?.previous) return tr('앞 글은 다른 페이지에 있습니다.');
  if (port === 'out' && edge?.next) return tr('뒤 글은 다른 페이지에 있습니다.');
  return '';
}
