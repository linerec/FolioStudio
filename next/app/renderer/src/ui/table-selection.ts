import type { TableSelection } from './textedit';

/** Select cells by their first column and row, keeping the table reader's order. */
export function selectedCells(sel: TableSelection): [number, number][] {
  const [left, top] = sel.from;
  const [right, bottom] = sel.to;
  return sel.info.cells
    .filter(({ cell: [column, row] }) => column >= left && column <= right && row >= top && row <= bottom)
    .map(({ cell }) => cell);
}
