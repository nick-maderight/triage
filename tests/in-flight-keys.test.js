const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const keydownStart = app.indexOf("  document.addEventListener('keydown', (e) => {");
const keydownEnd = app.indexOf('\n  });', keydownStart);
assert.ok(keydownStart >= 0 && keydownEnd > keydownStart, 'app.js defines the global key handler');
const keydown = app.slice(keydownStart, keydownEnd + '\n  });'.length);

// Runs the real global key handler, with or without a card on screen, and reports what `i` opened.
function pressI({ cards }) {
  const opened = [];
  let listener = null;
  const context = vm.createContext({
    S: { cards: cards ? [{ id: 'c1' }] : [], hidden: [], drafts: new Map() },
    document: {
      addEventListener: (type, fn) => {
        if (type === 'keydown') listener = fn;
      },
      querySelector: () => null,
      documentElement: { dataset: {} },
    },
    $: () => null,
    current: () => (cards ? { id: 'c1' } : null),
    textField: () => false,
    openWorking: () => opened.push('working'),
    openHistory: () => opened.push('history'),
    showDialog: () => {},
    closeFinished: () => {},
    focusPrimary: () => {},
  });
  vm.runInContext(keydown.replace("  document.addEventListener('keydown', (e) => {", 'globalThis.__handler = (e) => {').replace(/\n  \}\);$/, '\n};'), context);
  context.__handler({ key: 'i', metaKey: false, ctrlKey: false, altKey: false, isComposing: false, target: {}, preventDefault() {} });
  return { opened, listener };
}

test('i opens In flight with a card on screen', () => {
  assert.deepEqual(pressI({ cards: true }).opened, ['working']);
});

test('i opens In flight with no card on screen', () => {
  assert.deepEqual(pressI({ cards: false }).opened, ['working']);
});
