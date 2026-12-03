const assert = require('node:assert/strict');
const path = require('node:path');
const { root, runtime } = require('./i18n-source.cjs');
const { load } = runtime('en-US');
const { commandOwner } = load(path.join(root, 'ui/commandowner'));

const commands = {
  zoomIn: { label: 'Zoom In', keys: ['Ctrl+='] },
  zoomOut: { label: 'Zoom Out', keys: ['Ctrl+-'] },
  actualSize: { label: 'Actual Size', keys: ['Ctrl+1'] },
  second: { label: 'Second', keys: ['Ctrl+='] },
};
const owner = spec => commandOwner(spec, commands)?.id ?? null;
assert.equal(owner('ctrl+num1'), null);
assert.equal(owner('ctrl+1'), 'actualSize');
assert.equal(owner('ctrl+numadd'), 'zoomIn');
assert.equal(owner('ctrl+numsub'), 'zoomOut');
assert.equal(owner('ctrl+shift+numadd'), null);
assert.equal(owner('ctrl+alt+numadd'), null);
assert.equal(owner('ctrl+='), 'zoomIn');
console.log('Style shortcuts: keypad twins and command priority PASS');
