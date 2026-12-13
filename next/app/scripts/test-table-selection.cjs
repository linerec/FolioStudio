const assert = require('node:assert/strict');
const loadRendererTs = require('./load-renderer-ts.cjs');
const { cellAt, movedCell, tabTarget, selectedCells, selectedCellRecords } = loadRendererTs('ui/table-selection.ts');

// Keep the reader's order. A merged cell belongs to the range containing its first column and row.
const cells = [
  { cell: [2, 2], span: [2, 2], id: 'graphic', graphic: true },
  { cell: [0, 1], span: [2, 1] },
  { cell: [2, 1], span: [1, 1], id: 'empty', empty: true },
  { cell: [2, 0], span: [1, 1] },
  { cell: [1, 2], span: [1, 1], id: 'text', empty: false },
  { cell: [1, 3], span: [1, 1] },
  { cell: [3, 1], span: [1, 1] },
];
const select = (from, to) => selectedCells({ info: { cells }, from, to });
assert.deepEqual(select([1, 1], [2, 2]), [[2, 2], [2, 1], [1, 2]]);
assert.deepEqual(select([0, 1], [0, 1]), [[0, 1]]);
assert.deepEqual(select([3, 3], [3, 3]), []);
assert.deepEqual(selectedCells({ info: { cells: [] }, from: [0, 0], to: [1, 1] }), []);
const records = selectedCellRecords({ info: { cells }, from: [1, 1], to: [2, 2] });
assert.deepEqual(records, [cells[0], cells[2], cells[4]]);
console.log('PASS table selection bounds, merged cells, reader order, cell records and empty selections');

const info = { cells, rows: Array(4), columns: Array(4) };
assert.equal(cellAt(info, [3, 3]), cells[0]);
assert.equal(cellAt(info, [4, 3]), undefined);
assert.equal(cellAt(info, [1, 1]), cells[1]);
const end = [1, 1];
const move = (axis, direction, edge) => [...movedCell({ info, end }, { axis, direction, edge })];
assert.deepEqual(move(0, 1), [2, 1]);
assert.deepEqual(move(0, -1), [0, 1]);
assert.deepEqual(move(1, 1, true), [1, 3]);
assert.deepEqual(end, [1, 1]);

const order = cells.slice();
assert.equal(tabTarget(info, 'text', false), order[0]);
assert.equal(tabTarget(info, 'graphic', true), order[4]);
assert.equal(tabTarget(info, 'text', true), order[6]);
assert.equal(tabTarget(info, 'graphic', false), order[5]);
assert.equal(tabTarget({ cells: [order[0]] }, 'graphic', false), undefined);
assert.equal(tabTarget({ cells: [order[0]] }, 'graphic', true), undefined);
assert.equal(tabTarget(info, 'missing', false), order[3]);
assert.equal(tabTarget(info, 'missing', true), undefined);
assert.deepEqual(cells, order);
console.log('PASS merged-cell movement, Tab order, boundaries and missing cursor');
