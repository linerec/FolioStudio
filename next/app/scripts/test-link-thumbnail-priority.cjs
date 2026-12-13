const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');
const { test } = require('node:test');

class Canvas {
  constructor(list, top) { this.list = list; this.top = top; }
  closest() { return this.list; }
  getBoundingClientRect() { return { top: this.top, bottom: this.top + 10 }; }
}

function load(name, request) {
  const file = path.join(__dirname, '../renderer/src', name + '.ts');
  const js = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports = {};
  vm.runInNewContext(js, { exports, window: { folio: { request } }, Element: Canvas, require: () => ({}) });
  return exports;
}

const nextTurn = () => new Promise(resolve => setImmediate(resolve));

test('viewport changes reorder only pending renders at the same priority', async () => {
  const calls = [];
  const pixels = Uint8Array.of(10, 20, 30, 255);
  const request = async ({page}) => {
    calls.push(page);
    return {header: {ok: true, width: 1, height: 1}, body: pixels};
  };
  const { RenderQueue } = load('engine', request);
  const queue = new RenderQueue(1);
  const owners = [{}, {}, {}, {}];
  const pending = owners.map((owner, page) => queue.renderRegion(page, 1, [0, 0, 1, 1], 20, undefined, owner));
  pending.push(queue.render(4, 1, 0));
  queue.prioritizeRegions(owner => owner === owners[3]);
  const bitmaps = await Promise.all(pending);
  assert.deepEqual(calls, [0, 4, 3, 1, 2]);
  bitmaps.forEach((bitmap, page) => {
    assert.equal(bitmap.page, page);
    assert.deepEqual([...bitmap.pixels], [...pixels]);
  });
});

for (const profile of ['low', 'standard', 'high', 'legacy', 'unknown', 'failure']) {
  test('thumbnail priority with profile ' + profile, async () => {
    let requests = 0;
    const request = async () => {
      requests++;
      if (profile === 'failure') throw Error('unavailable');
      return {header: {ok: true, active: {profile}}};
    };
    const { linkThumbnailPriority } = load('ui/link-thumbnail-priority', request);
    const list = {
      isConnected: true, scrollTop: 0, contains: el => el.list === list,
      getBoundingClientRect: () => ({top: 10, bottom: 20}),
    };
    const rows = [new Canvas(list, 0), new Canvas(list, 11), new Canvas(list, 20), new Canvas({}, 11)];
    const selected = [];
    const painted = linkThumbnailPriority({prioritizeRegions: predicate => selected.push(...rows.filter(predicate))});
    painted(rows[0]);
    assert.equal(requests, 0);
    list.scrollTop = 11;
    painted(rows[0]);
    painted(rows[1]);
    await nextTurn();
    assert.equal(requests, 1);
    assert.deepEqual(selected, ['low', 'standard', 'high'].includes(profile) ? [rows[1]] : []);
    painted(rows[2]);
    assert.equal(requests, 1);
    list.scrollTop = 20;
    painted(rows[0]);
    list.isConnected = false;
    await nextTurn();
    assert.equal(selected.length, ['low', 'standard', 'high'].includes(profile) ? 1 : 0);
  });
}
