const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const start = app.indexOf('  function peekContent(pre) {');
const end = app.indexOf('  function setPeekState(state, detail = null) {', start);
assert.ok(start >= 0 && end > start, 'app.js holds the peek refresh');
const peekRefresh = app.slice(start, end);

// Runs the real refresh against a peek response. The dialog DOM is a small stand-in.
function refreshWith(data) {
  const content = { textContent: '', style: {}, classList: { contains: (name) => name === 'peek-content' } };
  const pre = {
    firstElementChild: content,
    scrollTop: 0,
    scrollHeight: 0,
    style: {},
    replaceChildren: () => {},
    clientWidth: 300,
  };
  const dialog = { open: true };
  const state = {
    peekPane: 'ompsdk:sid-1',
    peekToken: 1,
    peekFetching: 0,
    peekLoaded: false,
    peekUserScrolled: false,
    peekFollowBottom: true,
    peekModeTouched: false,
    peekWidth: 0,
    peekHeight: 0,
    peekMode: 'fit',
  };
  const context = vm.createContext({
    S: state,
    $: (selector) =>
      ({ '#peek': dialog, '#peek-text': pre, '#peek-fit-hint': {}, '#peek-state': { dataset: {} } })[selector] ?? {
        textContent: '',
        setAttribute() {},
        dataset: {},
      },
    paneApi: (pane) => `/v1/panes/${encodeURIComponent(pane)}`,
    api: async () => data,
    peekContent: () => content,
    peekFitSize: () => 12,
    peekLandscapeFits: () => false,
    peekAtBottom: () => true,
    applyPeekLayout: () => {},
    updatePeekModeButton: () => {},
    setPeekState: () => {},
    document: { createElement: () => ({ style: {}, classList: { contains: () => false } }) },
    innerWidth: 1000,
    innerHeight: 700,
  });
  vm.runInContext(`${peekRefresh}\nObject.assign(globalThis, { refreshPeek });`, context);
  return context.refreshPeek(1).then(() => content);
}

test('a peek refresh writes the transcript text into the dialog', async () => {
  const content = await refreshWith({ text: 'Done.\n\n● bash ls', state: 'waiting', width: 0, height: 0 });
  assert.equal(content.textContent, 'Done.\n\n● bash ls', 'the fetched transcript reaches the span');
});

test('a peek refresh with no text leaves the dialog empty', async () => {
  const content = await refreshWith({ state: 'waiting', width: 0, height: 0 });
  assert.equal(content.textContent, '', 'a missing text field writes nothing');
});
