// Every card action lives in one table in ui/app.js. These tests hold the dock, the keys and
// Enter to that table on every card shape. An action then looks and works the same on every
// card that offers it.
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
const slice = (from, to) => {
  const start = app.indexOf(from),
    end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, `app.js holds ${from.trim()}`);
  return app.slice(start, end);
};

function node(tag, props = {}, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props,
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}
function findNodes(value, predicate, found = []) {
  if (Array.isArray(value)) {
    for (const child of value) findNodes(child, predicate, found);
  } else if (value && typeof value === 'object') {
    if (predicate(value)) found.push(value);
    for (const child of value.children || []) findNodes(child, predicate, found);
  }
  return found;
}

// Loads the real action table with its helpers, the dock and Enter. Whatever an action does
// lands in `calls`.
const calls = [],
  context = vm.createContext({
    S: { pending: null, remoteSwapUntil: 0 },
    Date: { now: () => 1000 },
    enc: encodeURIComponent,
    ident: (kind, card) => `${kind}-${String(card.id).replace(/[^a-zA-Z0-9_-]/g, '-')}`,
    h: node,
    button: (_card, _control, className, props, onClick, ...children) =>
      node('button', { ...props, class: className, onclick: onClick }, ...children),
    draft: () => ({ step: 0 }),
    noteValue: () => null,
    $: (selector) => (selector === '#note' ? { focus: () => calls.push(['focus note']) } : null),
    openSheet: (card, mode, task) => calls.push(['dispatch', card.id, mode, task]),
    openPrompt: (card) => calls.push(['prompt', card.id]),
    act: (card, verb, body) => calls.push([verb, card.id, ...(body?.minutes ? [body.minutes] : [])]),
    openContext: (id) => calls.push(['context', id]),
    openPeek: (card) => calls.push(['peek', card.id]),
    jump: (card) => calls.push(['jump', card.id]),
    toggleOther: (card) => calls.push(['other', card.id]),
    copyReport: (card) => calls.push(['copy', card.id]),
    keyPicker: (id) => calls.push(['picker', id]),
    pick: (card, index) => calls.push(['pick', card.id, index]),
    primaryStep: (card) => calls.push(['step', card.id]),
    recIndex: () => 0,
  });
vm.runInContext(
  `${slice('  const ompsdkUri =', '  const current =')}\n` +
    `const node = (tag, props, ...children) => ({ tag, props: props || {}, children });\n` +
    `const h = (tag, props, ...children) => node(tag, props || {}, ...children);\n` +
    `const el = (tag, props, ...children) => h(tag, props || {}, ...children);\n` +
    `${['otherAllowed', 'dock', 'primary', 'answerLabel', 'resultMessage', 'optionTask', 'quickOf'].map(functionSource).join('\n')}\n` +
    'Object.assign(globalThis, { ACTIONS, actionOf, dock, primary, resultMessage });',
  context,
);
const { ACTIONS } = context;
const ran = (fn) => {
  calls.length = 0;
  fn();
  return calls.map((call) => call.join(' '));
};
const press = (card, key) =>
  ran(() => {
    const id = context.actionOf(card, key);
    if (id) ACTIONS[id].run(card);
  });
const buttonsOf = (card) =>
  findNodes(context.dock(card), (item) => item.tag === 'button').map((item) => ({
    label: item.children.filter((child) => typeof child === 'string').join(''),
    key: item.children.find((child) => child.tag === 'kbd').children.join(''),
    shortcuts: item.props['aria-keyshortcuts'],
    primary: item.props['data-primary'] === 'true',
    click: item.props.onclick,
  }));

const tmux = (pane) => ({ uri: `tmux://pane/${pane}`, pane }),
  options = [{ label: 'Yes', recommended: true }, { label: 'No' }],
  questions = [
    { label: 'First', question: 'Which one?', options },
    { label: 'Second', question: 'When?', options },
  ],
  step = { action: 'Grant read access.' };

// One card per shape the daemon queues. The shapes vary kind, harness, session,
// questions, an open step, a missing final report and an ended session.
const SHAPES = {
  ask: { id: 'ask', kind: 'ask', source: tmux('%1'), allow_other: true, options },
  'ask with questions': { id: 'ask-questions', kind: 'ask', source: tmux('%2'), allow_other: true, options, questions },
  plan: { id: 'plan', kind: 'plan', source: tmux('%4'), allow_other: true, options },
  finding: { id: 'finding', kind: 'finding', source: { uri: 'urn:rule' }, options },
  'finding with questions': { id: 'finding-questions', kind: 'finding', source: { uri: 'urn:rule' }, allow_other: true, options, questions },
  reply: { id: 'done:%5:entry', kind: 'info', source: tmux('%5'), body: 'Shipped the fix.', refs: ['/s/2026-12-25T00-00-00-000Z_01a2ade0-67e8-76f2-98c2-a2fe3acf0f8e.jsonl'] },
  'report with an open step': { id: 'done:%6:entry', kind: 'info', source: tmux('%6'), star: step },
  'reply without a final report': { id: 'done:%7:entry', kind: 'info', source: tmux('%7'), report_due: true },
  'ended session': { id: 'exited:%8:-', kind: 'info', source: tmux('%8') },
  notice: { id: 'notice', kind: 'info', source: { uri: 'urn:job' } },
  'notice with an open step': { id: 'notice-step', kind: 'info', source: { uri: 'urn:job' }, star: step },
  'warning notice': { id: 'warn', kind: 'info', source: { uri: 'urn:job' }, status: 'notice', level: 'warn', star: step },
  'record-only finding': { id: 'rec-finding', kind: 'finding', source: { uri: 'urn:rule' }, record_only: true, options },
  'info with note': { id: 'info-note', kind: 'info', source: tmux('%9'), note: 'some note' },
};

// The buttons each card shows, in order, each with its key. `*` marks the primary, which Enter
// runs. A card without one answers Enter with its recommended option.
const REST = ['Skip s', 'Later l'],
  PROMPT = ['Dispatch new session d', 'Send next prompt m', 'Acknowledge & close C', ...REST],
  REPLY = ['Acknowledge a', 'Skip s', 'Later l'],
  STEP = (pane) => ['*Plan next step p', 'Dispatch new session d', ...(pane ? ['Send next prompt m'] : []), 'Do next step D'];
const DOCKS = {
  ask: ['Yes x', ...PROMPT, 'Peek v', 'Jump J'],
  'ask with questions': ['Answer as recommended x', ...PROMPT, 'Peek v', 'Jump J'],
  plan: ['Yes x', ...PROMPT, 'Peek v', 'Jump J'],
  finding: ['Plan into + Act x', 'Dispatch new session d', ...REST],
  'finding with questions': ['Plan into + Act x', 'Dispatch new session d', ...REST],
  reply: ['*Acknowledge & close C', 'Dispatch new session d', 'Send next prompt m', 'Acknowledge a', 'Skip s', 'Context t', 'Later l', 'Peek v', 'Jump J'],
  'report with an open step': ['Plan into + Act x', ...STEP(true), 'Acknowledge & close C', ...REPLY, 'Peek v', 'Jump J'],
  'reply without a final report': ['*Acknowledge & close C', 'Dispatch new session d', 'Send next prompt m', 'Request final report r', ...REPLY, 'Peek v', 'Jump J'],
  'ended session': ['*Acknowledge & close C', 'Dispatch new session d', 'Send next prompt m', 'Restore run R', ...REPLY, 'Peek v', 'Jump J'],
  notice: ['*Acknowledge a', 'Dispatch new session d', ...REST],
  'notice with an open step': ['Plan into + Act x', ...STEP(false), ...REPLY],
  'warning notice': ['Plan into + Act x', ...STEP(false), ...REPLY],
  'record-only finding': ['Dispatch new session d', ...REST],
  'info with note': ['*Acknowledge & close C', 'Dispatch new session d', 'Send next prompt m', 'Acknowledge a', ...REST, 'Peek v', 'Jump J'],
};
// Keys that work without a button. Every card takes the other Dispatch modes and the Note
// field. The rest work only on the shapes listed beside them.
const KEYS_WITHOUT_BUTTON = ['p', 'f', 'A', 'P', 'n'],
  SHAPE_KEYS = {
    o: ['ask', 'ask with questions', 'plan', 'finding with questions'],
    w: ['reply'],
    e: ['plan'],
  };

// Pinned on purpose, because a key that moves makes the user relearn it.
const KEYS = {
  quick: 'x',
  plan: 'p',
  dispatchNew: 'd',
  nextPrompt: 'm',
  fix: 'f',
  act: 'A',
  planInto: 'P',
  doNext: 'D',
  close: 'C',
  request: 'r',
  restore: 'R',
  cli: 'O',
  ack: 'a',
  remind: 'M',
  skip: 's',
  context: 't',
  later: 'l',
  peek: 'v',
  files: 'V',
  jump: 'J',
  note: 'n',
  other: 'o',
  copy: 'w',
  executor: 'e',
};

test('every action keeps one key', () => {
  const keys = Object.fromEntries(Object.entries(ACTIONS).map(([id, action]) => [id, action.key]));
  assert.deepEqual(keys, KEYS);
  assert.equal(new Set(Object.values(keys)).size, Object.keys(keys).length, 'no two actions share a key');
});

test('each card shows one button per action it offers, under that action key', () => {
  assert.deepEqual(Object.keys(DOCKS), Object.keys(SHAPES), 'every shape has its dock listed');
  for (const [name, card] of Object.entries(SHAPES)) {
    const buttons = buttonsOf(card);
    assert.deepEqual(
      buttons.map((item) => `${item.primary ? '*' : ''}${item.label} ${item.key}`),
      DOCKS[name],
      `${name}: the dock`,
    );
    for (const item of buttons) {
      assert.equal(item.shortcuts.split(' ')[0], item.key, `${name}: ${item.label} advertises the key it shows`);
      assert.equal(item.shortcuts.endsWith(' Enter'), item.primary, `${name}: only the primary ${item.label} runs on Enter`);
    }
  }
});

test('a button and its key run the same action', () => {
  for (const [name, card] of Object.entries(SHAPES))
    for (const item of buttonsOf(card)) {
      const clicked = ran(item.click);
      assert.equal(clicked.length, 1, `${name}: ${item.label} runs one action`);
      assert.deepEqual(press(card, item.key), clicked, `${name}: ${item.key} runs ${item.label}`);
    }
});

test('a key does nothing on a card that does not offer its action', () => {
  for (const [name, card] of Object.entries(SHAPES)) {
    const live = new Set([
      ...buttonsOf(card).map((item) => item.key),
      ...KEYS_WITHOUT_BUTTON,
      ...Object.keys(SHAPE_KEYS).filter((key) => SHAPE_KEYS[key].includes(name)),
    ]);
    for (const key of Object.values(KEYS))
      assert.equal(press(card, key).length, live.has(key) ? 1 : 0, `${name}: ${key} ${live.has(key) ? 'runs' : 'is inert'}`);
  }
});

test('Enter runs the primary button, and the recommended option on a card without one', () => {
  for (const [name, card] of Object.entries(SHAPES)) {
    const lead = buttonsOf(card).find((item) => item.primary),
      expected = lead
        ? ran(lead.click)
        : [card.questions ? `step ${card.id}` : `pick ${card.id} 0`];
    assert.deepEqual(ran(() => context.primary(card)), expected, `${name}: Enter`);
  }
});

test('each key keeps one meaning on every card', () => {
  const { ask, finding, reply, notice } = SHAPES,
    report = SHAPES['report with an open step'];
  assert.deepEqual(press(reply, 'C'), ['close done:%5:entry']);
  assert.deepEqual(press(ask, 'C'), ['close ask'], 'C closes the session of a prompt too');
  assert.deepEqual(press(reply, 'a'), ['answer done:%5:entry']);
  assert.deepEqual(press(notice, 'a'), ['answer notice']);
  assert.deepEqual(press(SHAPES['reply without a final report'], 'r'), ['report done:%7:entry']);
  assert.deepEqual(press(SHAPES['ended session'], 'R'), ['restore exited:%8:-']);
  assert.deepEqual(press(finding, 's'), ['skip finding']);
  assert.deepEqual(press(finding, 't'), [], 't opens Context only on a card that names an omp session');
  assert.deepEqual(press(reply, 't'), ['context done:%5:entry']);
  assert.deepEqual(press(finding, 'l'), ['later finding 25'], 'l defers the card 25 minutes at once');
  assert.deepEqual(press(finding, 'n'), ['focus note']);
  assert.deepEqual(press(ask, 'o'), ['other ask']);
  assert.deepEqual(press(ask, 'v'), ['peek ask']);
  assert.deepEqual(press(ask, 'J'), ['jump ask']);
  // Dispatch opens in the card's session. A report's open step starts a session of its own.
  const launches = { d: ['', 'investigate'], f: ['', 'fix'], A: ['', 'act'], p: ['plan', 'act'], P: ['plan-into', 'act'] };
  for (const [key, [mode, task]] of Object.entries(launches))
    assert.deepEqual(press(finding, key), [`dispatch finding ${mode} ${task}`]);
  assert.deepEqual(press(report, 'p'), ['dispatch done:%6:entry plan act']);
  assert.deepEqual(press(report, 'D'), ['dispatch done:%6:entry goal act']);
  assert.deepEqual(press(report, 'd'), ['dispatch done:%6:entry  investigate']);
  assert.deepEqual(press(reply, 'w'), ['copy done:%5:entry']);
  assert.deepEqual(press(SHAPES.plan, 'e'), ['picker plan-executor']);
});

test('Dispatch advertises the mode keys that have no button of their own', () => {
  const shortcuts = (card) => buttonsOf(card).find((item) => item.label === 'Dispatch new session').shortcuts;
  assert.equal(shortcuts(SHAPES.finding), 'd f A p P');
  assert.equal(shortcuts(SHAPES['report with an open step']), 'd f A P', 'p belongs to Plan next step there');
});

test('an action announces the same result on every kind of card', () => {
  for (const kind of ['ask', 'plan', 'finding', 'info']) {
    const card = { id: kind, kind, title: 'Title', options: [{ label: 'Yes' }] },
      said = (verb, body = {}) => context.resultMessage(card, verb, body);
    assert.equal(said('skip'), 'Skipped · Title', kind);
    assert.equal(said('later', { minutes: 25 }), 'Later 25 minutes · Title', kind);
    assert.equal(said('close'), 'Closed · Title', kind);
    assert.equal(said('next-prompt', { text: 'go' }), 'Sent next prompt · Title', kind);
    assert.equal(said('dispatch', { mode: 'goal', task: 'investigate' }), 'Investigating · Title', kind);
    assert.equal(said('dispatch', { mode: 'goal', task: 'fix' }), 'Fixing · Title', kind);
    assert.equal(said('dispatch', { mode: 'goal', task: 'act' }), 'Acting · Title', kind);
    assert.equal(said('dispatch', { mode: 'plan-into', task: 'act' }), 'Planning · Title', kind);
    assert.equal(said('dispatch', { mode: 'plan', task: 'act' }), 'Planning · Title', kind);
  }
});

test('the primary and the other dock buttons wrap as one row', () => {
  for (const [name, card] of Object.entries(SHAPES)) {
    const isButton = (item) => item.tag === 'button' && !/\bquick-btn\b/.test(item.props.class);
    const dock = context.dock(card);
    const row = dock.children.find((child) => child && (child.props === 'dock-verbs' || (child.props && child.props.class === 'dock-verbs')));
    assert.ok(row, `${name}: the dock has a button row`);
    assert.deepEqual(findNodes(row, isButton), findNodes(dock, isButton), `${name}: no button wraps apart from the row`);
  }
});

test('only a quick suggestion carries a line of explanation', () => {
  const classed = (dock, name) => findNodes(dock, (item) => (item.props.class ?? item.props) === name).length;
  for (const [name, card] of Object.entries(SHAPES)) {
    const dock = context.dock(card);
    assert.equal(classed(dock, 'quick-help'), classed(dock, 'quick'), `${name}: no line without a quick suggestion`);
  }
});

test('an ompsdk and a dsh card offer the same actions on their session, but no Jump', () => {
  for (const engine of ['ompsdk', 'dsh']) {
    const id = `done:${engine}:sid-1:e1`,
      card = { id, kind: 'info', engine, source: { uri: `${engine}://session/sid-1` }, body: 'Done.', report_due: true };
    for (const [key, action] of [['v', 'peek'], ['O', 'cli'], ['C', 'close'], ['r', 'report']])
      assert.deepEqual(press(card, key), [`${action} ${id}`]);
    assert.deepEqual(press(card, 'J'), []);
  }
});

test('a dsh card offers Context by its session address, as its history row does', () => {
  const source = { uri: 'dsh://session/sid-1' };
  assert.deepEqual(press({ id: 'done', kind: 'info', engine: 'dsh', source }, 't'), ['context done']);
  assert.deepEqual(press({ id: 'handled', kind: 'info', source, refs: [] }, 't'), ['context handled']);
});
