import type { TableHit, TableInfo } from '../engine';

/** Selected table cells: the cell clicked (`anchor`) and the one dragged to (`end`), grown over
 * merged cells to `from`..`to` ([column, row]); the table as the Table menu sees it. */
export type TableSelection = Pick<TableHit, 'story' | 'table' | 'frame' | 'page'> & {
  anchor: [number, number]; end: [number, number]; from: [number, number]; to: [number, number]; info: TableInfo;
  /** The cell (its `Self`) whose text has the text cursor: the cell is not shown selected. */
  cursor?: string };

type Cell = TableInfo['cells'][number];

/** A point inside a merged cell belongs to the cell at its top left. */
export function cellAt(info: TableInfo, [col, row]: [number, number]): Cell | undefined {
  return info.cells.find(({ cell: [x, y], span }) =>
    x <= col && col < x + (span?.[0] ?? 1) && y <= row && row < y + (span?.[1] ?? 1));
}

/** Tab visits cell origins in row order. Only the caller knows whether to append a row. */
export function tabTarget(info: TableInfo, id: string, back: boolean): Cell | undefined {
  const order = [...info.cells].sort((a, b) => a.cell[1] - b.cell[1] || a.cell[0] - b.cell[0]);
  const index = order.findIndex(cell => cell.id === id);
  return order[index + (back ? -1 : 1)];
}

export type CellMove = { axis: 0 | 1; direction: -1 | 1; edge?: boolean; extend?: boolean };
export type CellSizeStep = { axis: 0 | 1; direction: -1 | 1; unit: string };

export type TableActions = {
  select: (anchor: [number, number], end: [number, number]) => void;
  exit: () => void;
  move: (move: CellMove) => void;
  resize: (step: CellSizeStep) => void;
  toggleAutogrow: () => void;
  /** The text cursor in a cell's text ([column, row]: Table ▸ Edit Header / Edit Footer). */
  edit: (cell: [number, number]) => void;
};

/** The active end crosses the entire merged cell. The engine expands the resulting selection. */
export function movedCell(sel: TableSelection, move: CellMove): [number, number] {
  const end: [number, number] = [...sel.end];
  const cell = cellAt(sel.info, end);
  const axis = move.axis, last = (axis === 0 ? sel.info.columns : sel.info.rows).length - 1;
  end[axis] = move.edge ? (move.direction < 0 ? 0 : last)
    : cell ? cell.cell[axis] + (move.direction < 0 ? -1 : cell.span[axis]) : end[axis] + move.direction;
  end[axis] = Math.max(0, Math.min(last, end[axis]));
  return end;
}

/** Select cells by their first column and row, keeping the table reader's order. */
export function selectedCellRecords(sel: TableSelection) {
  const [left, top] = sel.from;
  const [right, bottom] = sel.to;
  return sel.info.cells.filter(({ cell: [column, row] }) =>
    column >= left && column <= right && row >= top && row <= bottom);
}

export function selectedCells(sel: TableSelection): [number, number][] {
  return selectedCellRecords(sel).map(({ cell }) => cell);
}
