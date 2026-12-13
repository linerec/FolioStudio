const fs = require('node:fs');
const path = require('node:path');
const LIMIT = 1024 * 1024;
const kinds = new Set(['main-error', 'main-rejection', 'renderer-error', 'renderer-rejection', 'renderer-exit', 'engine-exit', 'engine-spawn', 'engine-self-check', 'reader-start']);
const types = new Set(['Error', 'TypeError', 'RangeError', 'ReferenceError', 'SyntaxError', 'URIError', 'AggregateError']);

// Only code coordinates pass through. Exception messages, function names, URLs and paths may contain document text.
function coordinates(stack) {
  if (typeof stack !== 'string') return [];
  return stack.split('\n').slice(1, 13).flatMap(line => {
    const at = line.match(/\b(main\.cjs|preload\.cjs|index-[\w-]{1,24}\.js|index\.js):(\d{1,9}):(\d{1,9})\)?$/);
    return at ? [at[1].split('-')[0].replace(/\.js$/, '') + ':' + at[2] + ':' + at[3]] : [];
  });
}

function write(root, kind, error, code) {
  if (!kinds.has(kind)) return;
  try {
    const dir = path.join(root, 'logs');
    fs.mkdirSync(dir, { recursive: true });
    const file = n => path.join(dir, 'app-' + n + '.log');
    const entry = JSON.stringify({ time: new Date().toISOString(), kind, type: types.has(error?.name) ? error.name : undefined,
      stack: coordinates(error?.stack), code: Number.isInteger(code) ? code : undefined }) + '\n';
    if (fs.existsSync(file(0)) && fs.statSync(file(0)).size + Buffer.byteLength(entry) > LIMIT) {
      for (let n = 4; n > 0; --n) if (fs.existsSync(file(n - 1))) fs.renameSync(file(n - 1), file(n));
    }
    fs.appendFileSync(file(0), entry);
  } catch { /* reporting must not cause another exception */ }
}

module.exports = { write };
