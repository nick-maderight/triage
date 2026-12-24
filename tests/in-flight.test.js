const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const source = app.match(new RegExp(`^  function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};
const helpers = app.slice(app.indexOf('  const ompsdkUri ='), app.indexOf('  // The three ways a session starts'));
const methods = ['loadWorking', 'showWorking', 'workingItem', 'openWorking', 'sourceName', 'emptyView']
  .map(functionSource)
  .join('\n');

function node(tag, props = {}, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props,
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}
const text = (value) => (typeof value === 'string' ? value : value?.children?.map(text).join('') || '');
const all = (view, match) =>
  view && typeof view === 'object'
    ? [...(match(view) ? [view] : []), ...view.children.flatMap((child) => all(child, match))]
    : [];
const rows = (view) => all(view, (part) => part.tag === 'li').map(text);
const settled = () => new Promise(setImmediate);

const pane = { uri: 'tmux://pane/%6', label: 'random:6 NAME: Fix greeting', cwd: '/home/u', pane: '%6', target: 'random:6.0' };
const dsh = { uri: 'dsh://session/a', label: 'A' };

function harness() {
  const count = { textContent: '' },
    button = { attributes: {}, setAttribute(name, value) { this.attributes[name] = value; } },
    list = { replaced: [], replaceChildren(...children) { this.replaced.push(children); }, contains: () => false },
    dialog = { open: false },
    opened = [],
    peeks = [];
  const context = vm.createContext({
    S: { working: undefined, cards: [], history: { error: null, today: 0 }, deferred: [], connection: 'connected' },
    $: (selector) => ({ '#working-count': count, '#btn-working': button, '#working-list': list, '#working': dialog, '#peek': { open: false } })[selector] || null,
    h: node,
    el: (tag, props, ...children) => node(tag, props || {}, ...children),
    api: () => Promise.resolve({ sessions: [] }),
    showDialog: (d) => opened.push(d),
    openPeek: (row) => peeks.push(row),
    document: { hidden: false, activeElement: null, getElementById: () => null },
    peekable: (row) => (row.source.pane ? row.source.pane : null),
    clock: () => '',
  });
  vm.runInContext(`${helpers}\n${methods}\nObject.assign(globalThis, { loadWorking, showWorking, workingItem, openWorking, emptyView });`, context);
  return { context, count, button, list, dialog, opened, peeks };
}

test('the bar count and the sheet rows follow the daemon answer', () => {
  const { context, count, list, button } = harness();
  context.showWorking([pane, dsh]);
  assert.equal(count.textContent, '2');
  const shown = list.replaced[0].map((row) => text(row));
  assert.equal(shown.length, 2);
  assert.match(shown[0], /NAME: Fix greeting/);
  assert.match(shown[0], /omp · random:6\.0/);
  assert.match(shown[1], /^A/);
});

test('a dsh session row has no Peek button', () => {
  const { context } = harness();
  const row = context.workingItem(dsh);
  assert.equal(all(row, (part) => part.tag === 'button').length, 0);
});

test('an omp pane row names omp and its target, and Peek opens that pane', () => {
  const { context, peeks } = harness();
  const row = context.workingItem(pane);
  assert.match(text(row), /omp · random:6\.0/);
  const peek = all(row, (part) => part.tag === 'button')[0];
  assert.ok(peek, 'the pane row has a Peek button');
  peek.props.onclick();
  assert.equal(peeks[0].source.pane, '%6');
});

test('zero sessions and a failed request each say so in the sheet', () => {
  const { context, count, list } = harness();
  context.showWorking([]);
  assert.equal(count.textContent, '0');
  assert.equal(text({ children: list.replaced[0] }), 'No session is at work.');
  context.showWorking(null);
  assert.equal(count.textContent, '');
  assert.equal(text({ children: list.replaced[1] }), 'Sessions could not be loaded.');
});

test('an unchanged answer redraws nothing', () => {
  const { context, list } = harness();
  context.showWorking([dsh]);
  context.showWorking([dsh]);
  assert.equal(list.replaced.length, 1);
});

test('the open sheet asks the daemon for its list', async () => {
  const { context, opened, count } = harness();
  const asked = [];
  context.api = (url) => {
    asked.push(url);
    return Promise.resolve({ sessions: [dsh] });
  };
  context.openWorking();
  await settled();
  assert.equal(opened.length, 1);
  assert.deepEqual(asked, ['/v1/working']);
  assert.equal(count.textContent, '1');
});

test('a session list never appears on the home view, whatever it holds', () => {
  const { context } = harness();
  context.S.working = [pane, dsh];
  const view = context.emptyView();
  assert.equal(text(view).includes('in flight'), false);
  assert.equal(rows(view).length, 0);
});
