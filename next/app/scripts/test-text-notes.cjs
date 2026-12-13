const assert = require('node:assert/strict');
const loadRendererTs = require('./load-renderer-ts.cjs');
const { noteInsertion, insertedNoteCursor, noteTarget } = loadRendererTs('ui/text-notes.ts');

const caret = { story: 'body', at: 3, anchor: 3 };
for (const kind of ['footnote', 'endnote']) {
  assert.equal(noteInsertion(kind, caret, true), undefined);
  assert.equal(noteInsertion(kind, { ...caret, nested: true }, false), undefined);
  assert.equal(noteTarget(kind), undefined);
  assert.equal(noteTarget(kind, { footnoteTarget: null, endnoteTarget: null }), undefined);
}
for (const [at, anchor] of [[3, 8], [8, 3]]) {
  const selection = { ...caret, at, anchor };
  assert.equal(noteInsertion('footnote', selection, false), undefined);
  const command = noteInsertion('endnote', selection, false);
  assert.deepEqual({ ...command }, { op: 'insertEndnote', story: 'body', at: 8 });
  assert.deepEqual({ ...insertedNoteCursor(command, { created: ['other'] }) }, { story: 'body', at: 9 });
}
const endnote = noteInsertion('endnote', caret, false);
assert.deepEqual({ ...endnote }, { op: 'insertEndnote', story: 'body', at: 3 });
assert.deepEqual({ ...insertedNoteCursor(endnote, {}) }, { story: 'body', at: 4 });

const footnote = noteInsertion('footnote', caret, false);
assert.deepEqual({ ...footnote }, { op: 'insertFootnote', story: 'body', at: 3 });
for (const created of [undefined, [], ['']]) assert.equal(insertedNoteCursor(footnote, { created }), undefined);
assert.deepEqual({ ...insertedNoteCursor(footnote, { created: ['first', 'second'] }) }, { story: 'first', at: 'end' });

const context = { footnoteTarget: 'fn', endnoteTarget: { story: 'en', at: 7 } };
assert.deepEqual({ ...noteTarget('footnote', context) }, { story: 'fn', at: 0 });
assert.deepEqual({ ...noteTarget('endnote', context) }, { story: 'en', at: 7 });
assert.equal(noteTarget('endnote', { endnoteTarget: { story: '', at: 0 } }), undefined);
assert.equal(noteTarget('footnote', { footnoteTarget: '' }), undefined);
console.log('PASS note insertion and navigation');
