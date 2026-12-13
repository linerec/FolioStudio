const assert = require('node:assert/strict');
const { test } = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const file = path.join(__dirname, '../renderer/src/ui/docview-page-jump.ts');
const js = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;

function fixture(request) {
  const exports = {};
  vm.runInNewContext(js, {exports, window: {folio: {request}}});
  const rect = {top: 10, bottom: 30, left: 20, right: 40};
  const view = {getBoundingClientRect: () => rect, contains: el => el === page};
  const page = {getBoundingClientRect: () => rect};
  let calls = 0;
  exports.pageJumpHints.set(page, () => calls++);
  return {page, view, hints: exports.pageJumpHints, jump: () => exports.hintPageJump(view, page), calls: () => calls};
}

for (const profile of ['standard', 'high', 'low', 'legacy', 'unknown']) {
  test('direct jump with ' + profile + ' profile', async () => {
    const f = fixture(async ({cmd}) => {
      assert.equal(cmd, 'performanceProfile');
      return {header: {ok: true, active: {profile}}};
    });
    await f.jump();
    assert.equal(f.calls(), Number(['standard', 'high'].includes(profile)));
  });
}

test('failure to read the profile leaves drawing to the observer', async () => {
  for (const request of [async () => { throw Error('engine unavailable'); }, async () => ({header: {ok: false}})]) {
    const f = fixture(request);
    await f.jump();
    assert.equal(f.calls(), 0);
  }
});

test('recheck the current viewport and mounted document when an engine reply arrives', async () => {
  for (const change of [
    f => { f.view.contains = () => false; },
    f => { f.hints.delete(f.page); },
    f => { f.hints.set(f.page, f.hints.get(f.page).bind(null)); },
    f => { f.view.getBoundingClientRect = () => ({top: 15, bottom: 15, left: 21, right: 24}); },
    f => { f.page.getBoundingClientRect = () => ({top: 15, bottom: 25, left: 21, right: 21}); },
    f => { f.page.getBoundingClientRect = () => ({top: 30, bottom: 60, left: 20, right: 40}); },
    f => { f.page.getBoundingClientRect = () => ({top: 10, bottom: 30, left: 40, right: 60}); },
  ]) {
    let reply;
    const f = fixture(() => new Promise(resolve => { reply = resolve; }));
    const pending = f.jump();
    change(f);
    reply({header: {ok: true, active: {profile: 'high'}}});
    await pending;
    assert.equal(f.calls(), 0);
  }
});
