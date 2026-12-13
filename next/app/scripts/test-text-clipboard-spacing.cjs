const assert = require('node:assert/strict');
const { clipboardSpacingCaretDelta } = require('./load-renderer-ts.cjs')('ui/text-clipboard-spacing.ts');

const cases = [
  ['cut before story end', '한 글', 2, 3, '', -1],
  ['cut between spaces', 'a b c', 2, 3, '', 0],
  ['cut after ideographic space', 'A\u3000cut。B', 2, 5, '', -1],
  ['cut between ideographic spaces', 'A\u3000cut\u3000B', 2, 5, '', 0],
  ['cut at story start', 'a b', 0, 1, '', 0],
  ['keep space before word', 'a xy', 2, 3, '', 0],
  ['paste between astral letters', '😀𐐀𐐀', 2, 2, '𐐀', 1],
  ['replace with word', 'abc', 1, 3, '한', 1],
  ['underscore and number', '_', 1, 1, '99', 1],
  ['paste after dependent vowel', 'AकाB', 3, 3, 'X', 1],
  ['paste starting with alphabetic mark', 'AB', 1, 1, '\u0345x', 1],
  ['paste after nonalphabetic mark', 'e\u0301', 2, 2, 'X', 0],
  ['leading space in clipboard', 'a', 1, 1, ' b', 0],
  ['leading punctuation in clipboard', 'a', 1, 1, '.b', 0],
  ['leading emoji in clipboard', 'a', 1, 1, '😀b', 0],
  ['paste after emoji', 'a😀', 2, 2, '한', 0],
  ['paste at start', 'a', 0, 0, '한', 0],
];
for (const closing of '.,;:!?)]}…。、\r\n\u2029') {
  cases.push(['cut before ' + JSON.stringify(closing), '𐐀 cut' + closing, 2, 5, '', -1]);
}
for (const [name, story, start, end, pasted, expected] of cases) {
  assert.equal(clipboardSpacingCaretDelta(story, start, end, pasted), expected, name);
}
console.log(cases.length + ' clipboard spacing caret adjustments passed');
