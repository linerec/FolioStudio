const assert = require('node:assert/strict');
const path = require('node:path');
const { root, runtime } = require('./i18n-source.cjs');
const { load } = runtime();
const { setLanguage } = load(path.join(root, 'i18n'));
const { levelLabel, modeLabel, MODES } = load(path.join(root, 'ui/effect-labels'));

const levels = ['object', 'stroke', 'fill', 'text', 'graphic'];
assert.deepEqual([...MODES], ['Normal', 'Multiply', 'Screen', 'Overlay', 'SoftLight', 'HardLight',
  'ColorDodge', 'ColorBurn', 'Darken', 'Lighten', 'Difference', 'Exclusion', 'Hue', 'Saturation', 'Color', 'Luminosity']);
setLanguage('en');
assert.deepEqual(levels.map(levelLabel), ['Object', 'Stroke', 'Fill', 'Text', 'Graphic']);
assert.equal(modeLabel('Multiply'), 'Multiply');
setLanguage('ko');
assert.deepEqual(levels.map(levelLabel), ['개체', '획', '칠', '텍스트', '그래픽']);
assert.equal(modeLabel('Multiply'), '곱하기');
assert.equal(modeLabel('unknown'), 'unknown');
console.log('PASS effect level labels in English and Korean');
