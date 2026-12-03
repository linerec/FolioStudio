const assert = require('node:assert/strict');
const loadRendererTs = require('./load-renderer-ts.cjs');
const { selectedCells } = loadRendererTs('ui/table-selection.ts');

// Keep the reader's order. A merged cell belongs to the range containing its first column and row.
const cells = [
  { cell: [2, 2], span: [2, 2] },
  { cell: [0, 1], span: [2, 1] },
  { cell: [2, 1], span: [1, 1] },
  { cell: [2, 0], span: [1, 1] },
  { cell: [1, 2], span: [1, 1] },
  { cell: [1, 3], span: [1, 1] },
  { cell: [3, 1], span: [1, 1] },
];
const select = (from, to) => selectedCells({ info: { cells }, from, to });
assert.deepEqual(select([1, 1], [2, 2]), [[2, 2], [2, 1], [1, 2]]);
assert.deepEqual(select([0, 1], [0, 1]), [[0, 1]]);
assert.deepEqual(select([3, 3], [3, 3]), []);
assert.deepEqual(selectedCells({ info: { cells: [] }, from: [0, 0], to: [1, 1] }), []);
console.log('PASS table selection bounds, merged cells, reader order and empty selections');
