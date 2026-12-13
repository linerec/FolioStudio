// Cell selection and cell commands share the document's text input queue.
// A cursor can denote either a text story or the content of a graphic cell.
import { useRef, useState } from 'react';
import { tableCells, tableHit, tableInfo, textCursor, textStory, type EditCommand,
  type TableInfo, type TextHit, type TextRect } from '../engine';
import { t as tr } from '../i18n';
import { cellAt, movedCell, tabTarget, type TableActions, type TableSelection } from './table-selection';
import { cellSizeCommands, cellSizeLabel } from './tablekeysize';
import { scalarCount } from './text-boundaries';

type Cell = TableInfo['cells'][number];
type SelectionRequest = Omit<TableSelection, 'from' | 'to' | 'info'>;
type TextEditor = {
  alive: () => boolean;
  story: () => string | undefined;
  startText: (cursor: TextHit & { anchor: number; text: string }) => void;
  clearText: () => void;
  refresh: () => Promise<void>;
  focus: () => void;
  exit: () => void;
  enqueue: (work: () => Promise<void>) => void;
  edit: (label: string, commands: EditCommand[]) => Promise<boolean>;
  onTable: (selection: TableSelection | null) => void;
  onTableKey: (event: KeyboardEvent) => boolean | undefined;
};

function cellCursor({ story, table, frame, page }: TableSelection, { cell, id }: Cell) {
  return { story, table, frame, page, anchor: cell, end: cell, cursor: id };
}

export function useTableEditor(text: TextEditor) {
  const { enqueue, focus, exit, clearText } = text;
  const cells = useRef<TableSelection | null>(null);
  const [cellRects, setCellRects] = useState<TextRect[]>([]);
  const [cellState, setCellState] = useState<TableSelection | null>(null);
  const publishCells = (sel: TableSelection | null, rects: TextRect[]) => {
    cells.current = sel; setCellRects(rects); setCellState(sel); text.onTable(sel);
  };
  const clearCells = () => publishCells(null, []);

  /** Selects cells of a table (kept inside the table, which may have changed). */
  const selectCells = async (sel: SelectionRequest) => {
    let info: TableInfo;
    try { info = (await tableInfo(sel.table)).table; } catch { clearCells(); return; }
    if (!info.rows.length || !info.columns.length) { clearCells(); return; }
    const clamp = (c: [number, number]): [number, number] => [Math.min(c[0], info.columns.length - 1), Math.min(c[1], info.rows.length - 1)];
    const anchor = clamp(sel.anchor), end = clamp(sel.end);
    const r = await tableCells(sel.story, sel.table, anchor, end);
    if (!text.alive()) return;
    publishCells({ ...sel, anchor, end, from: r.from, to: r.to, info }, sel.cursor ? [] : r.rects);
  };

  /** A click may start text editing, extend a range or stop a drag at the edge of a table. */
  const pointCell = async (page: number, x: number, y: number, extend: boolean, sameStory: boolean) => {
    const cell = (await tableHit(page, x, y)).hit;
    const c = cells.current;
    if (!cell) {
      if (sameStory && c) return { stop: true };
      if (c) clearCells();
      return { stop: false };
    }
    const same = c?.table === cell.table ? c : null;
    if ((sameStory || extend) && same && same.cursor !== cell.id) {
      clearText();
      await selectCells({ ...same, cursor: undefined, end: cell.cell });
      return { stop: true };
    }
    if (sameStory && !same) return { stop: true };
    if (!(sameStory || extend) || !same) {
      await selectCells({ story: cell.story, table: cell.table, frame: cell.frame, page: cell.page,
        anchor: cell.cell, end: cell.cell, cursor: cell.id });
    }
    return { stop: false, cell };
  };

  /** Tab selects all text. Edit Header and Edit Footer put the caret at the end. */
  const enterCell = async (sel: SelectionRequest & { cursor: string }, select: boolean) => {
    const { text: content } = await textStory(sel.cursor);
    await textCursor(sel.cursor);
    const at = scalarCount(content);
    text.startText({ story: sel.cursor, frame: sel.frame, page: sel.page, at, anchor: select ? 0 : at, text: content });
    await selectCells(sel);
    await text.refresh();
    focus();
  };

  const tabCell = (back: boolean) => enqueue(async () => {
    const c = cells.current;
    if (!c?.cursor || text.story() === undefined) return;
    let next = tabTarget(c.info, c.cursor, back);
    if (!next && back) return;
    // Only Tab in the last text cell inserts a row.
    if (!next) {
      const last = c.info.rows.length - 1;
      const inserted = await text.edit(tr('행 삽입'), [{ op: 'insertRows', table: c.table, at: last, count: 1, before: false }]);
      if (!inserted) return;
      const info = (await tableInfo(c.table)).table;
      next = info.cells.find(x => x.cell[1] === last + 1 && x.cell[0] === 0);
      if (!next) return;
    }
    const sel = cellCursor(c, next);
    if (next.graphic) {
      clearText();
      await selectCells(sel);
      focus();
    } else await enterCell(sel, true);
  });

  /** Escape switches between the graphic content and the cell. Arrows stop at the table edge. */
  const graphicCellKey = (e: React.KeyboardEvent) => {
    const c = cells.current;
    if (!c || e.ctrlKey || e.metaKey || e.altKey) return false;
    const one = c.from[0] === c.to[0] && c.from[1] === c.to[1];
    const here = c.cursor ? c.info.cells.find((x) => x.id === c.cursor) : one ? cellAt(c.info, c.from) : undefined;
    if (!here?.graphic) return false;
    if (e.key === 'Escape') {
      enqueue(async () => {
        await selectCells({ ...cellCursor(c, here), cursor: c.cursor ? undefined : here.id });
        focus();
      });
      return true;
    }
    const go = (next: Cell | undefined) => {
      if (!next) return;
      const sel = cellCursor(c, next);
      enqueue(async () => {
        if (next.graphic) { await selectCells(sel); focus(); }
        else await enterCell(sel, true);
      });
    };
    if (e.key === 'Tab') {
      go(tabTarget(c.info, here.id, e.shiftKey));
      return true;
    }
    if (e.shiftKey) return false;
    const [col, row] = here.cell;
    if (e.key === 'ArrowLeft') go(cellAt(c.info, [col - 1, row]));
    else if (e.key === 'ArrowRight') go(cellAt(c.info, [col + (here.span?.[0] ?? 1), row]));
    else if (e.key === 'ArrowUp') go(cellAt(c.info, [col, row - 1]));
    else if (e.key === 'ArrowDown') go(cellAt(c.info, [col, row + (here.span?.[1] ?? 1)]));
    else return false;
    return true;
  };

  /** True skips text handling. Unclaimed keys on a cell selection still bubble to document commands. */
  const handleTableKey = (e: React.KeyboardEvent) => {
    if (!cells.current) return false;
    const consume = () => { e.stopPropagation(); e.preventDefault(); };
    if ((text.story() === undefined && graphicCellKey(e)) || text.onTableKey(e.nativeEvent)) {
      consume();
      return true;
    }
    if (text.story() === undefined) {
      if (e.key === 'Escape') { consume(); exit(); }
      return true;
    }
    if (!cells.current?.cursor || cells.current.cursor !== text.story()) return false;
    if (e.key === 'Tab' && !e.ctrlKey && !e.altKey && !e.metaKey) {
      consume();
      tabCell(e.shiftKey);
      return true;
    }
    if (e.key !== 'Escape') return false;
    consume();
    enqueue(async () => {
      const c = cells.current;
      if (!c) return;
      clearText();
      await selectCells({ ...c, cursor: undefined });
    });
    return true;
  };

  const actions: TableActions | null = cellState ? {
    toggleAutogrow: () => enqueue(async () => {
      const c = cells.current; if (!c) return;
      const { table: info } = await tableInfo(c.table);
      const rows = Array.from({ length: c.to[1] - c.from[1] + 1 }, (_, i) => c.from[1] + i);
      const autoGrow = !rows.every(i => info.rows[i].autoGrow);
      if (await text.edit(tr('행 자동 증가 전환'), [{ op: 'setRows', table: c.table, rows, autoGrow }])) {
        await selectCells(c);
        focus();
      }
    }),
    resize: step => enqueue(async () => {
      const c = cells.current; if (!c || c.cursor) return;
      const commands = await cellSizeCommands(c, step);
      if (commands.length && await text.edit(cellSizeLabel(step.axis), commands)) {
        await selectCells(c);
        focus();
      }
    }),
    move: move => enqueue(async () => {
      const c = cells.current; if (!c || (c.cursor && !move.edge)) return;
      const end = movedCell(c, move);
      if (c.cursor) {
        const target = cellAt(c.info, end);
        if (target) await enterCell(cellCursor(c, target), true);
        return;
      }
      await selectCells({ ...c, anchor: move.extend ? c.anchor : end, end }); focus();
    }),
    select: (anchor, end) => enqueue(async () => { const c = cells.current; if (c) await selectCells({ ...c, anchor, end }); }),
    edit: (cell) => enqueue(async () => {
      const c = cells.current, x = c?.info.cells.find((k) => k.cell[0] === cell[0] && k.cell[1] === cell[1]);
      if (c && x) await enterCell(cellCursor(c, x), false);
    }),
    exit,
  } : null;

  return { cells, cellState, cellRects, clearCells, selectCells, pointCell, handleTableKey, actions };
}
