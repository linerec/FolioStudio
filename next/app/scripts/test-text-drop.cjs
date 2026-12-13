const assert = require('node:assert/strict');
const { droppedTextStart, textDropEdit } = require('./load-renderer-ts.cjs')('ui/text-drop.ts');

const cases = [
  // Updated story, dragged text, expected position before spacing edits, selected start.
  ['aaaa', 'aa', 1, 1],                 // exact overlapping match
  ['a..a', 'a', 2, 3],                  // closer match on the right
  ['a.a', 'a', 1, 0],                   // equal distances: earlier occurrence
  ['😀한🙂글한🙂', '한🙂', 3, 4],          // offsets and fragment length count scalars
  ['...끝', '끝', 0, 3],                 // both ends of the search window are included
  ['끝...', '끝', 3, 0],
  ['....끝', '끝', 0, 0],                // outside the window: keep the expected position
  ['끝....', '끝', 4, 4],
  ['한', '한국', 1, 1],                  // no complete match
  ['', '', 0, 0],
];
for (const [story, dropped, expected, start] of cases) {
  assert.equal(droppedTextStart(story, dropped, expected), start, JSON.stringify([story, dropped, expected]));
}
console.log(cases.length + ' text drop positions passed');

const source = { story: 'one', lo: 3, hi: 5 };
const fragment = { text: '한😀', xml: '<Content>한😀</Content>' };
const drops = [
  // Destination, copy flag, expected start before spacing, operation order.
  ['one', 9, false, 7, ['paste', 'cut']],
  ['one', 1, false, 1, ['cut', 'paste']],
  ['two', 9, false, 9, ['cut', 'paste']],
  ['one', 9, true, 9, ['paste']],
  ['one', 1, true, 1, ['paste']],
  ['two', 4, true, 4, ['paste']],
];
for (const [story, at, copy, expectedStart, order] of drops) {
  for (const smartSpacing of [false, true]) {
    const cut = [{ op: 'deleteText', story: 'one', start: 3, end: 5 }];
    const paste = [{ op: 'pasteText', story, at, fragment }];
    if (smartSpacing) {
      cut.push({ op: 'adjustSpacing', story: 'one', start: 3, end: 3 });
      paste.push({ op: 'adjustSpacing', story, start: at, end: at + 2 });
    }
    const expected = { commands: order.flatMap(op => ({ cut, paste })[op]), expectedStart };
    const edit = textDropEdit(source, { story, at }, fragment, { copy, smartSpacing });
    assert.deepEqual(structuredClone(edit), expected, JSON.stringify({ story, at, copy, smartSpacing }));
  }
}
console.log(drops.length * 2 + ' text drop command sequences passed');
