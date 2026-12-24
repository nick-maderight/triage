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

const methods = ['setConnection', 'emptyView', 'retryNow', 'sourceName', 'loadWorking', 'snapshot', 'restore']
  .map(functionSource)
  .join('\n');
const helpers = app.slice(app.indexOf('  const ompsdkUri ='), app.indexOf('  // The three ways a session starts'));

function node(tag, props = {}, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props,
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}

const text = (value) =>
  typeof value === 'string' ? value : value?.children?.map(text).join('') || '';

// Every node in the view that `match` picks, in page order.
const all = (view, match) =>
  view && typeof view === 'object'
    ? [...(match(view) ? [view] : []), ...view.children.flatMap((child) => all(child, match))]
    : [];
const rows = (view) => all(view, (part) => part.tag === 'li').map(text);
const settled = () => new Promise(setImmediate);

function heading(view) {
  if (!view) return null;
  if (view.tag === 'h2') return text(view);
  for (const child of view.children || []) {
    const result = heading(child);
    if (result) return result;
  }
  return null;
}

// Runs the connection functions with fake timers: flush() fires every pending timer at once.
function harness() {
  const connection = { dataset: {}, setAttribute() {} },
    label = { textContent: '' },
    rendered = [],
    calls = [],
    timers = new Map();
  let nextTimer = 0;
  const context = vm.createContext({
    S: {
      connection: 'connected',
      initialized: true,
      cards: [],
      history: { loading: false, loaded: true, error: null, today: 0, lastAt: null },
      offline: false,
      offlineTimer: 0,
      reconnectTimer: 0,
      reconnectDelay: 1000,
    },
    $: (selector) => (selector === '#connection' ? connection : label),
    h: node,
    el: (tag, props, ...children) => node(tag, props || {}, ...children),
    clock: (ms) => new Date(ms).toISOString().slice(11, 16),
    document: { hidden: false },
    api: () => Promise.resolve({ sessions: [] }),
    openPeek() {},
    chip: (kind) => node('span', `chip-${kind}`, kind),
    render: () => rendered.push(heading(context.emptyView())),
    setTimeout: (fn) => {
      timers.set(++nextTimer, fn);
      return nextTimer;
    },
    clearTimeout: (id) => timers.delete(id),
    connectStream: () => calls.push('connectStream'),
    refresh: () => {
      calls.push('refresh');
      return Promise.resolve();
    },
  });
  vm.runInContext(
    `${helpers}\n${methods}\nObject.assign(globalThis, { setConnection, emptyView, retryNow, loadWorking, snapshot, restore });`,
    context,
  );
  const flush = () => {
    for (const [id, fn] of [...timers]) {
      timers.delete(id);
      fn();
    }
  };
  return { context, connection, label, rendered, calls, flush };
}

test('a drop that outlasts the grace period shows the offline view, and recovery restores inbox zero', () => {
  const { context, connection, label, rendered, flush } = harness();

  context.setConnection('reconnecting');
  assert.deepEqual(rendered, [], 'the queue stays on screen during the grace period');
  flush();
  context.setConnection('connected');

  assert.deepEqual(rendered, ['Daemon unreachable', 'Nothing needs you'], 'empty view follows disconnect and recovery');
  assert.equal(connection.dataset.state, 'connected');
  assert.equal(label.textContent, 'Connected');
});

test('a drop that recovers within the grace period never shows the offline view', () => {
  const { context, rendered, flush } = harness();

  context.setConnection('reconnecting');
  context.setConnection('connected');
  flush();

  assert.deepEqual(rendered, []);
});

test('Retry now skips the reconnect backoff', () => {
  const { context, calls, flush } = harness();
  context.S.reconnectTimer = context.setTimeout(() => calls.push('backoff'));
  context.S.reconnectDelay = 8000;

  context.retryNow();
  flush();

  assert.deepEqual(calls, ['connectStream']);
  assert.equal(context.S.reconnectTimer, 0);
  assert.equal(context.S.reconnectDelay, 1000);

  context.retryNow();
  assert.deepEqual(calls, ['connectStream', 'refresh'], 'with no backoff pending, Retry now refreshes the queue');
});

test('deferred cards show one line with their count and earliest return', () => {
  const { context } = harness();
  context.S.deferred = [
    { id: 'a', until_ms: Date.UTC(2026, 0, 2, 9, 40) },
    { id: 'b', until_ms: Date.UTC(2026, 0, 2, 8, 10) },
  ];
  const line = (node) => {
    if (!node || typeof node !== 'object') return null;
    if (node.props?.class === 'home-stat' && text(node).includes('snoozed')) return text(node);
    for (const child of node.children || []) {
      const found = line(child);
      if (found) return found;
    }
    return null;
  };
  assert.equal(line(context.emptyView()), '2 snoozed next back at 08:10');
});

test('the home shows no snoozed line without deferred cards', () => {
  const { context } = harness();
  assert.equal(text(context.emptyView()).includes('snoozed'), false);
});

test('the handled line stays while a known history reloads', () => {
  const { context } = harness();
  Object.assign(context.S.history, { loading: true, loaded: false, today: 3 });
  assert.match(text(context.emptyView()), /3 handled today/);
});

const pane = { uri: 'tmux://pane/%6', label: 'random:6 🐛 NAME: Fix greeting', cwd: '/home/u/leadflow', pane: '%6', target: 'random:6.0' };

test('the home counts the sessions at work and names each one', () => {
  const { context } = harness();
  context.S.working = [pane, { uri: 'ompsdk://session/abc', label: 'new print skill', cwd: '/home/u' }];
  const view = context.emptyView();
  assert.match(text(view), /2 in flight/);
  assert.deepEqual(rows(view), ['NAME: Fix greetingomp · random:6.0Peek', 'new print skillompsdkPeek']);
});

test('Peek in a row opens the pane of that row', () => {
  const { context } = harness();
  const opened = [];
  context.openPeek = (card) => opened.push(card.source.pane);
  context.S.working = [{ ...pane, pane: '%5' }, pane];
  all(context.emptyView(), (part) => part.tag === 'button')[1].props.onclick();
  assert.deepEqual(opened, ['%6']);
});

test('the home says zero in flight and lists nothing when no session works', () => {
  const { context } = harness();
  context.S.working = [];
  const view = context.emptyView();
  assert.match(text(view), /0 in flight/);
  assert.deepEqual(rows(view), []);
});

test('the home leaves the count out until the daemon has answered', () => {
  const { context } = harness();
  context.S.working = null;
  assert.equal(text(context.emptyView()).includes('in flight'), false);
});

test('a changed list of working sessions redraws the home once', async () => {
  const { context, rendered } = harness();
  const asked = [];
  context.$ = () => null;
  context.api = (url) => {
    asked.push(url);
    return Promise.resolve({ sessions: [{ uri: 'dsh://session/a', label: 'A' }] });
  };
  for (let i = 0; i < 2; i++) {
    context.loadWorking();
    await settled();
  }
  assert.deepEqual(asked, ['/v1/working', '/v1/working']);
  assert.equal(rendered.length, 1);
  assert.deepEqual(rows(context.emptyView()), ['Adsh']);
});

test('a failed request drops the count instead of keeping a stale one', async () => {
  const { context } = harness();
  context.S.working = [{ uri: 'dsh://session/a', label: 'A' }];
  context.$ = () => null;
  context.api = () => Promise.reject(new Error('down'));
  context.loadWorking();
  await settled();
  assert.equal(context.S.working, null);
  assert.equal(text(context.emptyView()).includes('in flight'), false);
});

test('a dialog that opens while the request is out holds the list still', async () => {
  const { context, rendered } = harness();
  let open = null;
  context.$ = (selector) => (selector.includes('dialog') ? open : null);
  context.S.working = [];
  context.api = () => Promise.resolve({ sessions: [pane] });
  context.loadWorking();
  open = {};
  await settled();
  assert.equal(rendered.length, 0);
  open = null;
  context.loadWorking();
  await settled();
  assert.equal(rendered.length, 1, 'the list catches up once the dialog is closed');
});

test('focus on a Peek button neither stops the refresh nor moves when the list redraws', async () => {
  const { context, rendered } = harness();
  const focused = [];
  context.S.working = [pane];
  context.S.drafts = new Map();
  const button = () => {
    const { id } = all(context.emptyView(), (part) => part.tag === 'button')[0].props;
    return { id, focus: () => focused.push(id) };
  };
  const active = button();
  context.document = {
    hidden: false,
    activeElement: active,
    querySelector: () => null,
    getElementById: (id) => (id === button().id ? button() : null),
  };
  const list = { contains: (part) => part === active };
  context.$ = (selector) => (selector.includes('.home-working') ? list : null);
  context.render = () => {
    const view = context.snapshot();
    rendered.push('home');
    context.restore(view, false);
  };
  context.api = () => Promise.resolve({ sessions: [pane, { uri: 'dsh://session/a', label: 'A' }] });
  context.loadWorking();
  await settled();
  assert.deepEqual(rendered, ['home']);
  assert.deepEqual(focused, [active.id]);
});
