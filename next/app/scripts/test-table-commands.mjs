import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const server = await createServer({
  root: fileURLToPath(new URL('../renderer/', import.meta.url)),
  configFile: false,
  server: { middlewareMode: true, watch: null, ws: false },
  optimizeDeps: { noDiscovery: true },
});
try {
  const { tableCommands } = await server.ssrLoadModule('/src/ui/tables.tsx');
  const edits = [], dialogs = [], selections = [];
  const commands = (overrides = {}) => tableCommands({
    editable: true, text: null, cells: null, clip: null,
    units: { horizontal: 'pt', vertical: 'pt' },
    edit: (_label, ops) => edits.push(...ops),
    open: dialog => dialogs.push(dialog),
    actions: { current: { select: (a, b) => selections.push([a, b]) } },
    ...overrides,
  });
  const enabled = map => Object.keys(map).filter(id => map[id].run);
  const text = { story: 'story', start: 3, end: 6 };
  const cells = {
    table: 'table', from: [0, 1], to: [1, 2], anchor: [1, 2],
    info: {
      columns: [20, 30], rows: [{}, { keepWithNext: true }, {}], header: 1, footer: 0,
      cells: [0, 1, 2].flatMap(y => [0, 1].map(x => ({ cell: [x, y], span: [1, 1] }))),
    },
  };
  const clip = { table: 'source', kind: 'rows', from: 0, to: 1, columns: 2, rows: 4 };

  const empty = commands();
  assert.deepEqual(enabled(empty), []);
  const readOnly = commands({ editable: false, cells, text, clip });
  assert.deepEqual(Object.keys(readOnly), Object.keys(empty));
  assert.deepEqual(enabled(readOnly), []);
  assert.deepEqual(enabled(commands({ text: { ...text, end: text.start }, clip })), ['table.create']);
  const story = commands({ text });
  assert.deepEqual(enabled(story), ['table.create', 'table.convertText']);
  story['table.create'].run();
  story['table.convertText'].run();
  assert.deepEqual(dialogs, [{ kind: 'create' }]);
  assert.deepEqual(edits.pop(), { op: 'convertToTable', story: 'story', start: 3, end: 6 });

  const range = commands({ cells, text, clip });
  assert.deepEqual(Object.keys(range), Object.keys(empty));
  for (const id of ['table.create', 'table.convertText', 'id.table.delete.column', 'id.table.editFooter',
    'id.table.tableOptions.alternatingFills', 'id.table.splitCellVertically']) {
    assert.equal(range[id].run, undefined, id);
  }
  for (const id of ['id.table.distributeRowsEvenly', 'id.table.delete.row', 'table.key.keepWithNextRow',
    'table.merge', 'id.table.pasteBefore', 'id.table.pasteAfter', 'id.table.select.cell']) range[id].run();
  assert.deepEqual(edits, [
    { op: 'distributeRows', table: 'table', first: 1, last: 2 },
    { op: 'deleteRows', table: 'table', at: 1, count: 2 },
    { op: 'setRowKeeps', table: 'table', rows: [1, 2], keep_with_next: false, start: undefined },
    { op: 'mergeCells', table: 'table', from: [0, 1], to: [1, 2] },
    { op: 'pasteRows', table: 'table', source: 'source', from: 0, to: 1, at: 1, before: true },
    { op: 'pasteRows', table: 'table', source: 'source', from: 0, to: 1, at: 2, before: false },
  ]);
  assert.deepEqual(selections, [[[1, 2], [1, 2]]]);
  assert.equal(commands({ cells })['id.table.pasteBefore'].run, undefined);
  assert.equal(commands({ cells, clip: { ...clip, columns: 3 } })['id.table.pasteAfter'].run, undefined);
  const column = { ...clip, table: cells.table, kind: 'columns', rows: 3, to: 0 };
  commands({ cells, clip: column })['id.table.pasteAfter'].run();
  assert.deepEqual(edits.pop(), { op: 'pasteColumns', table: 'table', from: 0, to: 0, at: 1, before: false });
  console.log('PASS table menu selection, read-only, story text, cell ranges and clipboard');
} finally {
  await server.close();
}
