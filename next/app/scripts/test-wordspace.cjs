// Exercise the same range replies and edit batches as the renderer without starting Electron.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const source = fs.readFileSync(path.join(__dirname, '../renderer/src/ui/wordspace.ts'), 'utf8');
const js = ts.transpileModule(source, { compilerOptions: {
  module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022,
} }).outputText;

function scenario(text, trackingAt, fails = () => false) {
  const reads = [];
  const edits = [];
  const engine = {
    textStory: async () => ({ text }),
    textFormat: async (_, start, end) => {
      reads.push([start, end]);
      if (fails(start, end)) throw Error('unreadable format');
      const values = new Set(Array.from({ length: end - start }, (_, i) => trackingAt(start + i)));
      return { format: { tracking: values.size === 1 ? trackingAt(start) : null } };
    },
  };
  const api = {};
  vm.runInNewContext(js, { exports: api, require: name => {
    if (name === '../engine') return engine;
    if (name === '../i18n') return { t: label => label };
    throw Error(name);
  } });
  const run = (step, start = 0, end = [...text].length) => api.stepWordSpaces(
    { story: 's', start, end }, step, (_, commands) => edits.push(Array.from(commands,
      op => [op.start, op.end, op.props.tracking])),
  );
  return { run, reads, edits };
}

async function main() {
  const uniform = scenario('𐐀' + 'A '.repeat(2001), () => 0);
  assert.equal(await uniform.run(2.12345), 2000);
  assert.deepEqual(uniform.edits, [Array.from({ length: 2000 }, (_, i) => [2*i+2, 2*i+3, 2.1235])]);
  assert.ok(uniform.reads.length < 100 && uniform.reads.every(([a,b]) => b-a <= 64));

  const mixed = scenario(' 𐐀\u00a0\u2009\u202f\u3000\t ', i => [0,9,null,9998,'unknown',-999,0,3][i]);
  assert.equal(await mixed.run(20, 1, 7), 4);
  assert.deepEqual(mixed.edits, [[[2,3,20], [3,4,10000], [4,5,20], [5,6,-979]]]);

  const boundary = scenario(' '.repeat(140), i => i < 80 ? 0 : 40);
  await boundary.run(20);
  assert.deepEqual(boundary.edits, [Array.from({ length: 140 }, (_, i) => [i,i+1,i < 80 ? 20 : 60])]);
  assert.ok(boundary.reads.length < 80);

  const unset = scenario(' '.repeat(2000), () => null);
  await unset.run(20);
  assert.ok(unset.reads.length <= 2002);
  assert.deepEqual(unset.edits, [Array.from({ length: 2000 }, (_, i) => [i,i+1,20])]);

  const sparse = scenario(' ' + 'x'.repeat(300) + ' ', () => -999);
  await sparse.run(-20);
  assert.deepEqual(sparse.reads, [[0,1], [301,302]]);
  assert.deepEqual(sparse.edits, [[[0,1,-1000], [301,302,-1000]]]);

  const noSpaces = scenario('𐐀\t\r', () => 0);
  assert.equal(await noSpaces.run(20), 0);
  assert.deepEqual([noSpaces.reads, noSpaces.edits], [[], []]);

  const unreadableSpan = scenario(' '.repeat(140), () => 10, (a,b) => b-a > 1);
  await unreadableSpan.run(20);
  assert.ok(unreadableSpan.reads.length <= 142);
  assert.deepEqual(unreadableSpan.edits, [Array.from({ length: 140 }, (_, i) => [i,i+1,30])]);

  const unreadableSpace = scenario(' x ', () => 10, (_,b) => b === 3);
  await assert.rejects(unreadableSpace.run(20), /unreadable format/);
  assert.deepEqual(unreadableSpace.edits, []);
  console.log('PASS 8 word spacing cases');
}

main().catch(error => { console.error(error); process.exitCode = 1; });
