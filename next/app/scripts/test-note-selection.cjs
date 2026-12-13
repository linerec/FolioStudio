const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');
const loadRendererTs = require('./load-renderer-ts.cjs');

// Drive the hook's registered commands with a fixed inspector response and observe the
// active row handed to the panel on the next render. No editor or clock is needed.
const filename = path.resolve(__dirname, '../renderer/src/features/editorial/useNotes.tsx');
const { outputText } = ts.transpileModule(fs.readFileSync(filename, 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX, target: ts.ScriptTarget.ES2022 },
});
const editorial = [
  { id: 'other', notes: [{ at: 0 }] },
  { id: 'body', notes: [1, 4, 4, 9].map(at => ({ at })) },
];

async function check(command, op, success) {
  const state = [];
  let slot = 0;
  let opened = 0;
  const deps = {
    react: {
      useState(initial) {
        const i = slot++;
        if (!(i in state)) state[i] = initial;
        return [state[i], value => { state[i] = value; }];
      },
      useEffect() {},
    },
    'react/jsx-runtime': require('react/jsx-runtime'),
    '../../i18n': { tr: text => text },
    './types': { timestamp: () => 'date' },
    './NotesPanel': { NotesPanel: () => null },
    './row-navigation': loadRendererTs('features/editorial/row-navigation.ts'),
  };
  const exports = {};
  vm.runInNewContext(outputText, { exports, require: name => deps[name] }, { filename });
  const ctx = {
    info: { editorial }, editable: true, user: 'tester', selection: { story: 'body', start: 4, end: 5 },
    edit: async (_label, [edit]) => { assert.equal(edit.op, op); return success ? {} : null; },
    show: () => { opened++; },
  };
  const render = () => { slot = 0; return exports.useNotes(ctx); };
  await render().commands['id.type.notes.' + command].run();
  // The New Note handler returns void while its edit completes asynchronously.
  await new Promise(resolve => setImmediate(resolve));
  ctx.selection = null;
  const active = render().panel.props.active;
  assert.equal(active?.story, success ? 'body' : undefined);
  assert.equal(active?.index, success ? 1 : undefined);
  assert.equal(opened, success ? 1 : 0);
}

(async () => {
  for (const success of [true, false]) {
    await check('newNote', 'insertNote', success);
    await check('convertToNote', 'convertToNote', success);
  }
  console.log('PASS both note commands select the first tied row after success and skip selection on failure');
})().catch(error => { console.error(error); process.exitCode = 1; });
