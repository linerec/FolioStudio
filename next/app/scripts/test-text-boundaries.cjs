// Scalar offsets are the positions understood by the story editor.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const source = fs.readFileSync(path.join(__dirname, '../renderer/src/ui/text-boundaries.ts'), 'utf8');
const js = ts.transpileModule(source, { compilerOptions: {
  target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS,
} }).outputText;
const api = {};
vm.runInNewContext(js, { exports: api });

// Text, grapheme stops, word starts for navigation, and segment ends for double-click.
const cases = [
  ['', [0], [], []],
  [' 한글,  ABC!\r\n99', [0,1,2,3,4,5,6,7,8,9,10,12,13,14], [1,6,12], [1,3,4,6,9,10,12,14]],
  ['한e\u0301', [0,3,5], [0], [5]],
  ['👩🏽‍💻 🇰🇷!', [0,4,5,7,8], [], [4,5,7,8]],
  ["can't—42.5", [0,1,2,3,4,5,6,7,8,9,10], [0,6], [5,6,10]],
  ['\r\r', [0,1,2], [], [1,2]],
  ['!?　', [0,1,2,3], [], [1,2,3]],
];
let positions = 0;
for (const [text, characters, words, ends] of cases) {
  const length = characters.at(-1);
  assert.equal(api.scalarCount(text), length);
  for (let at = 0; at <= length; at++) {
    const where = JSON.stringify(text) + ' at ' + at;
    for (const [unit, stops] of [['character', characters], ['word', words]]) {
      const previous = stops.filter(stop => stop < at).at(-1) ?? 0;
      const next = stops.find(stop => stop > at) ?? length;
      assert.equal(api.textBoundary(text, at, unit, -1), previous, where);
      assert.equal(api.textBoundary(text, at, unit, 1), next, where);
    }
    // A hit inside a grapheme snaps left, including a hit on the story end.
    const snapped = characters.filter(stop => stop <= at).at(-1);
    assert.equal(api.textBoundary(text, at + 1, 'character', -1), snapped, where);
    const endIndex = ends.findIndex(end => end > at);
    const range = api.wordRangeAt(text, at);
    assert.deepEqual(range && [range.start, range.end],
      endIndex < 0 ? undefined : [ends[endIndex - 1] ?? 0, ends[endIndex]], where);
    positions++;
  }
}
console.log(cases.length + ' text cases, ' + positions + ' scalar positions passed');

// Selection includes the CR. A final CR starts one more (empty) paragraph.
const paragraphCases = [
  ['', [0]],
  ['😀한', [0]],
  ['\r\r', [0, 1, 2]],
  ['😀한\r\r끝\r', [0, 3, 4, 6]],
  ['\r한글\r👩🏽‍💻', [0, 1, 4]],
  ['A\nB\u2029C\r\nD', [0, 6]],
];
let paragraphPositions = 0;
for (const [text, starts] of paragraphCases) {
  const length = Array.from(text).length;
  for (let at = 0; at <= length; at++) {
    const where = JSON.stringify(text) + ' at ' + at;
    const previous = starts.filter(start => start < at).at(-1) ?? 0;
    const current = starts.filter(start => start <= at).at(-1);
    const next = starts.find(start => start > at) ?? length;
    assert.equal(api.textBoundary(text, at, 'paragraph', -1), previous, where);
    assert.equal(api.textBoundary(text, at, 'paragraph', 1), next, where);
    const { start, end } = api.paragraphRangeAt(text, at);
    assert.deepEqual([start, end], [current, next], where);
    paragraphPositions++;
  }
}
console.log(paragraphCases.length + ' paragraph cases, ' + paragraphPositions + ' scalar positions passed');
