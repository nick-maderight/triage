const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const read = (name) => fs.readFileSync(path.join(__dirname, '..', 'ui', name), 'utf8');

test('every class the page writes has a CSS rule or a selector that reads it', () => {
  const app = read('app.js'),
    css = read('style.css').replace(/\/\*[\s\S]*?\*\//g, ''),
    written = [
      ...read('index.html').matchAll(/\bclass="([^"]*)"/g),
      ...app.matchAll(/\bclass: '([^']*)'/g),
      ...app.matchAll(/\b(?:el|h)\(\s*'[\w-]+',\s*'([^']*)'/g),
    ].flatMap((match) => match[1].split(/\s+/).filter(Boolean)),
    names = [...new Set(written)],
    used = (name) => css.match(new RegExp(`\\.${name}(?![\\w-])`)) || app.match(new RegExp(`['"\`][^'"\`\\n]*\\.${name}(?![\\w-])`));

  assert.ok(names.includes('card-head') && names.includes('list-panel'), 'the scan reads the page');
  assert.deepEqual(names.filter((name) => !used(name)), [], 'these classes have no CSS rule and no reader');
});
