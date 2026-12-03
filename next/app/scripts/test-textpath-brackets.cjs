const assert = require('node:assert/strict');
const loadRendererTs = require('./load-renderer-ts.cjs');
const { placeBracket, hitBracket } = loadRendererTs('features/tools/textpath-brackets.ts');
const { findItem } = loadRendererTs('inspect.ts');

const item = { transform: [1, 0, 0, 1, 0, 0] };
const handle = x => ({ at: x, point: [x, 0], tangent: [1, 0] });
const handles = { start: handle(0), end: handle(40), center: handle(20), above: 8, below: 2 };

// At 2 px/pt the line height scales, while the grab tolerances stay in pixels.
const hits = [
  [[3.5, -17], 'start'], [[3.51, -17], null], [[0, -17.01], null],
  [[0, 5], 'start'], [[0, 5.01], null], [[80, 0], 'end'],
  [[43.5, -14], 'center'], [[43.51, -14], null], [[40, -14.01], null],
  [[47, 3], 'center'], [[47.01, 3], null], [[40, 3.01], null],
];
for (const [point, expected] of hits) {
  assert.equal(hitBracket(item, handles, point, 2), expected, String(point));
}

const turned = { transform: [0, 2, -3, 0, 10, 20] };
const placed = placeBracket(turned, handle(10));
assert.deepEqual([...placed.p], [10, 40]);
assert.deepEqual([...placed.t], [0, 1]);
assert.deepEqual([...placed.n], [1, -0]);
assert.equal(hitBracket(turned, handles, [37, 40], 2), 'start');
assert.equal(hitBracket(turned, handles, [37.01, 40], 2), null);

const together = { ...handles, end: handles.start, center: handles.start };
assert.equal(hitBracket(item, together, [0, 0], 1), 'start');
assert.equal(hitBracket(item, { ...handles, center: handles.end }, [40, 0], 1), 'end');

const child = { id: 'shared', children: [] };
const group = { id: 'group', children: [child] };
const master = { id: 'parent-only', children: [{ id: 'shared', children: [] }] };
const page = { items: [group], masterItems: [master] };
const found = findItem(page, 'shared');
assert.equal(found.item, child);
assert.deepEqual([...found.path], [group, child]);
assert.equal(findItem(page, 'parent-only').item, master);
assert.equal(findItem(page, 'missing'), null);
assert.equal(findItem(null, 'missing'), null);
console.log('PASS text path bracket geometry, hit order and page item lookup');
