// Manage the selected text path's bracket drag and preview. The engine projects the pointer onto the path.
import { useEffect, useRef, useState } from 'react';
import type { EditCommand } from '../../engine';
import { findItem, type PageItems } from '../../inspect';
import { t as tr } from '../../i18n';
import type { SelEntry } from '../../ui/overlay';
import { inDesignZoom, snapPointer } from '../../ui/dragunit';
import { hitBracket, type BracketHandles, type BracketKind, type BracketView } from './textpath-brackets';
import type { ToolId } from '../../ui/tools';

/** Pointer travel (screen px) below which a press on a handle is only a click. */
const CLICK_PX = 2;

type Event = React.PointerEvent<HTMLDivElement>;
type Props = {
  tool: ToolId; editable: boolean; selection: SelEntry[];
  peek: (page: number) => PageItems | null | undefined;
  pxPerPt: (el: HTMLElement, rect: DOMRect) => number;
  /** The spread coordinates of a page's top left corner (the engine's `point` is in spread coordinates). */
  origin: (page: number) => [number, number];
  turned: (page: number) => boolean;
  edit: (label: string, commands: EditCommand[]) => Promise<unknown> | unknown;
};
type Drag = { id: string; page: number; el: HTMLElement; which: BracketKind; from: [number, number]; press: [number, number]; moved: boolean; last: [number, number] };

const SHAPES = new Set(['line', 'rectangle', 'oval', 'polygon']);
const bracketTools = (tool: ToolId) => tool === 'selection' || tool === 'direct' || tool === 'typePath';

export function useTextPathBrackets(p: Props) {
  const only = p.selection.length === 1 && !p.selection[0].content ? p.selection[0] : null;
  const items = only ? p.peek(only.page) : null;
  const item = only && items ? findItem(items, only.id)?.item ?? null : null;
  const eligible = !!item && SHAPES.has(item.kind) && bracketTools(p.tool);
  const [data, setData] = useState<{ id: string; handles: BracketHandles; draggable: boolean } | null>(null);
  const [dragView, setDragView] = useState<{ which: BracketKind; handles: BracketHandles } | null>(null);
  const drag = useRef<Drag | null>(null);
  const busy = useRef(false);
  const queued = useRef<[number, number] | null>(null);

  // The handles of the selected item, again when the page's items change (an edit, an undo).
  useEffect(() => {
    if (!eligible || !only) { setData(null); return; }
    let live = true;
    void window.folio.request({ cmd: 'textPathBrackets', target: only.id }).then(({ header }) => {
      if (live) setData(header.ok && header.supported ? { id: only.id, handles: header.handles as BracketHandles, draggable: !!header.draggable } : null);
    }).catch(() => { if (live) setData(null); });
    return () => { live = false; };
  }, [eligible, only?.id, items]);

  const mine = eligible && item && data?.id === item.id ? data : null;

  /** The pointer as the engine reads it: page point, rounded to InDesign's drag grid, in spread coordinates. */
  const pointer = (d: Drag, e: Event): [number, number] => {
    const r = d.el.getBoundingClientRect(), s = p.pxPerPt(d.el, r), z = inDesignZoom(s), o = p.origin(d.page);
    return [snapPointer((e.clientX - r.left) / s, z) + o[0], snapPointer((e.clientY - r.top) / s, z) + o[1]];
  };
  const preview = (d: Drag, point: [number, number]) => {
    if (busy.current) { queued.current = point; return; }
    busy.current = true;
    void window.folio.request({ cmd: 'textPathBrackets', target: d.id, drag: { which: d.which, point, from: d.from } }).then(({ header }) => {
      if (drag.current === d && header.ok && header.supported) setDragView({ which: d.which, handles: header.handles as BracketHandles });
    }).catch(() => {}).finally(() => {
      busy.current = false;
      const next = queued.current;
      queued.current = null;
      if (next && drag.current === d) preview(d, next);
    });
  };

  const down = (e: Event, at: { index: number; el: HTMLElement } | null) => {
    if (!at || !mine || !item || !only || only.page !== at.index || !mine.draggable || !p.editable || item.locked || (p.tool !== 'selection' && p.tool !== 'direct') || p.turned(at.index)) return false;
    const r = at.el.getBoundingClientRect(), s = p.pxPerPt(at.el, r);
    const which = hitBracket(item, mine.handles, [e.clientX - r.left, e.clientY - r.top], s);
    if (!which) return false;
    e.preventDefault();
    const d: Drag = { id: item.id, page: at.index, el: at.el, which, from: [0, 0], press: [e.clientX, e.clientY], moved: false, last: [0, 0] };
    d.from = pointer(d, e);
    d.last = d.from;
    drag.current = d;
    return true;
  };
  const move = (e: Event) => {
    const d = drag.current;
    if (!d) return false;
    if (Math.hypot(e.clientX - d.press[0], e.clientY - d.press[1]) > CLICK_PX) d.moved = true;
    if (d.moved) { d.last = pointer(d, e); preview(d, d.last); }
    return true;
  };
  const up = (e: Event) => {
    const d = drag.current;
    drag.current = null;
    setDragView(null);
    if (!d) return false;
    move(e);
    if (!d.moved) return true;
    const point = pointer(d, e);
    void Promise.resolve(p.edit(tr('패스에 입력 괄호 끌기'), [{ op: 'setTextPathBracket', id: d.id, which: d.which, point, from: d.from }])).catch(() => {});
    return true;
  };
  const cancel = () => { drag.current = null; setDragView(null); };

  /** What a page draws: the handles (the dragged state while a bracket is in the pointer's hand) of the selected text path on it. */
  const view = (page: number): BracketView | null => {
    if (!mine || !only || only.page !== page) return null;
    return { id: mine.id, handles: dragView?.handles ?? mine.handles, dragging: dragView?.which ?? null };
  };
  return { down, move, up, cancel, view, active: () => drag.current !== null };
}
