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

function node(tag, props = {}, ...children) {
  return { tag, props, children: children.flat(Infinity).filter(Boolean) };
}

function findNodes(value, predicate, found = []) {
  if (Array.isArray(value)) {
    for (const child of value) findNodes(child, predicate, found);
  } else if (value && typeof value === 'object') {
    if (predicate(value)) found.push(value);
    findNodes(value.children, predicate, found);
  }
  return found;
}

function harness(state, hash = '') {
  const calls = { act: [], sheets: [], toasts: [], said: [], renders: [], replaced: [] };
  const context = vm.createContext({
    S: state,
    draft(card) {
      if (!state.drafts.has(card.id)) state.drafts.set(card.id, { other: '', note: '', open: false });
      return state.drafts.get(card.id);
    },
    act: (...args) => calls.act.push(args),
    openSheet: (...args) => calls.sheets.push(args),
    optionTask: () => 'act',
    noteValue: () => null,
    otherAllowed: () => false,
    actionBlocked: () => false,
    toggleOther() {},
    pickStep() {},
    h: node,
    el: (tag, props, ...children) => node(tag, props || {}, ...children),
    button: (_card, _key, className, props, onClick, ...children) =>
      node('button', { ...props, class: className, onClick }, ...children),
    toast: (text, error) => calls.toasts.push([text, error]),
    announce: (text) => calls.said.push(text),
    render: (view) => calls.renders.push(view),
    snapshot: () => ({ scroll: 40 }),
    $: () => null,
    location: { hash, pathname: '/', search: '' },
    history: { replaceState: (...args) => calls.replaced.push(args) },
  });
  return { context, calls };
}

const recordCard = {
  id: 'urn:leadflow:one',
  kind: 'finding',
  record_only: true,
  options: [{ label: 'Send' }, { label: 'Hold' }],
};

test('a record-only option that needs text waits for its input and says so', () => {
  const card = {
    id: 'urn:leadflow:needs',
    kind: 'finding',
    record_only: true,
    options: [
      { label: 'Send my text below', needs: 'text' },
      { label: 'Refine', needs: 'text_or_note' },
      { label: 'Hold' },
    ],
  };
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map() };
  const { context, calls } = harness(state);
  const focused = [];
  context.$ = (selector) => ({ focus: () => focused.push(selector) });
  context.noteValue = (c) => context.draft(c).note.trim() || null;
  vm.runInContext(`${['recordText', 'pick'].map(functionSource).join('\n')}\nglobalThis.ui = { pick };`, context);

  context.draft(card).note = 'a note';
  context.ui.pick(card, 0);
  assert.deepEqual(calls.act, [], 'a text-only choice does not send the note');
  assert.deepEqual(calls.toasts, [['Type in Your text before choosing Send my text below.', true]]);
  assert.deepEqual(focused, ['#record-text']);

  context.ui.pick(card, 1);
  assert.equal(calls.act.length, 1, 'a text-or-note choice takes the note when the box is empty');
  assert.equal(calls.act[0][2].note, 'a note');

  context.draft(card).note = '';
  calls.toasts.length = 0;
  context.ui.pick(card, 1);
  assert.equal(calls.act.length, 1, 'no words at all sends nothing');
  assert.deepEqual(calls.toasts, [['Type in Your text or the note before choosing Refine.', true]]);

  context.ui.pick(card, 2);
  assert.equal(calls.act.length, 2, 'a choice with no input requirement goes through');
});

test('a record-only option sends its number with the typed text and never opens a sheet', () => {
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map() };
  const { context, calls } = harness(state);
  context.draft(recordCard).other = 'line one\nline two';
  vm.runInContext(`${['recordText', 'pick'].map(functionSource).join('\n')}\nglobalThis.ui = { pick };`, context);
  context.ui.pick(recordCard, 1);
  assert.deepEqual(calls.sheets, [], 'no dispatch sheet, so nothing launches');
  assert.equal(calls.act.length, 1);
  const [card, verb, body] = calls.act[0];
  assert.equal(card, recordCard);
  assert.equal(verb, 'answer');
  assert.deepEqual(JSON.parse(JSON.stringify(body)), { option: 1, text: 'line one\nline two', note: null });
});

test('the Your text submit sends its text verbatim with no option', () => {
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map() };
  const { context, calls } = harness(state);
  context.draft(recordCard).other = '  keep  \nthese lines';
  vm.runInContext(
    `${['recordText', 'sendRecord', 'recordForm'].map(functionSource).join('\n')}\nglobalThis.ui = { recordForm };`,
    context,
  );
  const form = findNodes(context.ui.recordForm(recordCard), (item) => item.tag === 'form')[0];
  form.props.onsubmit({ preventDefault() {} });
  assert.equal(calls.act.length, 1);
  assert.deepEqual(JSON.parse(JSON.stringify(calls.act[0][2])), {
    option: null,
    text: '  keep  \nthese lines',
    note: null,
  });
});

test('an empty Your text submit sends nothing and says what it wants', () => {
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map() };
  const { context, calls } = harness(state);
  context.draft(recordCard).other = '   ';
  vm.runInContext(
    `${['recordText', 'sendRecord', 'recordForm'].map(functionSource).join('\n')}\nglobalThis.ui = { recordForm };`,
    context,
  );
  const form = findNodes(context.ui.recordForm(recordCard), (item) => item.tag === 'form')[0];
  form.props.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls.act, []);
  assert.deepEqual(calls.toasts, [['Type an answer first.', true]]);
  assert.deepEqual(calls.said, ['Error: Type an answer first.']);
});

test('the card hash opens queued cards and distinguishes deferred links from answered links', () => {
  const other = { id: 'urn:leadflow:two', kind: 'finding', record_only: true, options: [] };
  const deferred = { id: 'urn:leadflow:later', until_ms: Date.UTC(2030, 0, 1) };
  const state = { pending: null, cards: [recordCard, other], hidden: [], status: '', deferred: [deferred], idx: 0, drafts: new Map(), initialized: true };
  const { context, calls } = harness(state, `#card=${encodeURIComponent(other.id)}`);
  vm.runInContext(
    `${['selectHashCard', 'answeredLinkView', 'showInbox'].map(functionSource).join('\n')}\nglobalThis.ui = { selectHashCard, answeredLinkView };`,
    context,
  );
  context.ui.selectHashCard();
  assert.equal(state.idx, 1);
  assert.equal(state.linkAnswered, false);
  assert.equal(calls.renders[0].scroll, 0, 'the linked card opens at the top');

  const deferredMessage = `This request is deferred until ${new Date(deferred.until_ms).toLocaleString()}.`;
  context.location.hash = `#card=${encodeURIComponent(deferred.id)}`;
  context.ui.selectHashCard();
  assert.equal(state.linkAnswered, true, 'the deferred notice replaces the card until the reader moves on');
  assert.equal(state.idx, 1, 'a deferred card leaves the selection alone');
  assert.deepEqual(calls.said, [deferredMessage]);

  context.location.hash = `#card=${encodeURIComponent('urn:leadflow:gone')}`;
  context.ui.selectHashCard();
  assert.equal(state.linkAnswered, true, 'the line replaces the card until the reader moves on');
  assert.equal(state.idx, 1, 'an unknown card leaves the selection alone');
  assert.deepEqual(calls.toasts, [], 'the notice is a line, not a toast');
  assert.deepEqual(calls.said, [deferredMessage, 'This request was already answered.']);
  const line = findNodes(context.ui.answeredLinkView(), (item) => item.tag === 'p')[0];
  assert.deepEqual(line.children, ['This request was already answered.']);
});

const sliceBetween = (from, to) => {
  const start = app.indexOf(from),
    end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, `app.js holds ${from.trim()}`);
  return app.slice(start, end);
};
// The action table, Enter and the key handler load from app.js as the page runs them.
const ACTION_SOURCE = sliceBetween('  const ompsdkUri =', '  function optionTask(');
const KEY_SOURCE = sliceBetween('  const textField =', "  document.addEventListener('click'");
function loadActions(context) {
  vm.runInContext(
    `${ACTION_SOURCE}\n${['recordText', 'pick', 'primary', 'move', 'resultMessage'].map(functionSource).join('\n')}\n` +
      'Object.assign(globalThis, { ACTIONS, actionOf, labelOf, current, primary, resultMessage });',
    context,
  );
}
function keyHarness(state) {
  const made = harness(state);
  const listeners = {};
  Object.assign(made.context, {
    document: { addEventListener: (type, fn) => (listeners[type] = fn), querySelector: () => null },
    HTMLInputElement: class {},
    HTMLTextAreaElement: class {},
    HTMLSelectElement: class {},
  });
  loadActions(made.context);
  vm.runInContext(KEY_SOURCE, made.context);
  return { ...made, listeners };
}
const keyEvent = (key) => ({ key, target: { closest: () => null }, metaKey: false, ctrlKey: false, altKey: false, isComposing: false, preventDefault() {} });

test('a record-only finding offers the launch actions like any finding', () => {
  const { context } = harness({ pending: null, remoteSwapUntil: 0, drafts: new Map() });
  loadActions(context);
  for (const [key, id] of [['d', 'dispatchNew'], ['f', 'fix'], ['A', 'act'], ['p', 'plan'], ['P', 'planInto']])
    assert.equal(context.actionOf(recordCard, key), id, `${key} opens ${id} on a record-only card`);
  assert.equal(context.labelOf(recordCard, 'dispatchNew'), 'Dispatch new session', 'the dispatch button shows');
});

test('while an answered line shows, keys do not act on the card it hides', () => {
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map(), cards: [recordCard], idx: 0, linkAnswered: true };
  const { calls, listeners } = keyHarness(state);
  for (const key of ['1', '2', 'Enter', 'd', 's', 'l']) listeners.keydown(keyEvent(key));
  assert.deepEqual(calls.act, [], 'no answer or skip reaches the hidden card');
  assert.deepEqual(calls.sheets, [], 'no dispatch sheet opens for it');
  listeners.keydown(keyEvent('j'));
  assert.equal(state.linkAnswered, false, 'j still moves off the line');
});

test('a move off an answered line renders the card, even when the index stays put', () => {
  const state = { pending: null, remoteSwapUntil: 0, drafts: new Map(), cards: [recordCard], idx: 0, linkAnswered: true };
  const { context, calls } = harness(state);
  loadActions(context);
  context.move(1);
  assert.equal(state.linkAnswered, false);
  assert.equal(calls.renders.length, 1, 'the card replaces the line');
});

test('a removed card hash clears the answered line', () => {
  const state = { pending: null, cards: [recordCard], idx: 0, drafts: new Map(), linkAnswered: true, initialized: true };
  const { context, calls } = harness(state, '');
  vm.runInContext(`${functionSource('selectHashCard')}\nglobalThis.ui = { selectHashCard };`, context);
  context.ui.selectHashCard();
  assert.equal(state.linkAnswered, false);
  assert.equal(calls.renders.length, 1, 'the inbox comes back');
});

test('the Show the inbox button clears the line and drops the card hash', () => {
  const state = { pending: null, cards: [recordCard], idx: 0, drafts: new Map(), linkAnswered: true, initialized: true };
  const { context, calls } = harness(state, '#card=gone');
  vm.runInContext(`${['answeredLinkView', 'showInbox'].map(functionSource).join('\n')}\nglobalThis.ui = { answeredLinkView };`, context);
  const [button] = findNodes(context.ui.answeredLinkView(), (item) => item.tag === 'button');
  assert.deepEqual(button.children, ['Show the inbox']);
  button.props.onclick();
  assert.equal(state.linkAnswered, false);
  assert.deepEqual(calls.replaced, [[null, '', '/']]);
  assert.equal(calls.renders.length, 1);
});

test('a card link waits for the first queue before it claims the card is answered', () => {
  const state = { pending: null, cards: [], idx: 0, drafts: new Map(), initialized: false };
  const { context, calls } = harness(state, `#card=${encodeURIComponent('urn:leadflow:one')}`);
  vm.runInContext(`${functionSource('selectHashCard')}\nglobalThis.ui = { selectHashCard };`, context);
  context.ui.selectHashCard();
  assert.equal(state.linkAnswered, undefined, 'the card link waits for the queue');
  assert.equal(state.linkPending, true, 'the link resolves once the queue arrives');
  assert.deepEqual(calls.said, []);
  assert.deepEqual(calls.renders, []);
});

test('a malformed card hash is treated as an unknown link and startup continues', () => {
  const state = { pending: null, cards: [recordCard], hidden: [], status: '', deferred: [], idx: 0, drafts: new Map(), initialized: true };
  const { context, calls } = harness(state, '#card=%');
  vm.runInContext(`${functionSource('selectHashCard')}\nglobalThis.ui = { selectHashCard };`, context);
  assert.doesNotThrow(() => context.ui.selectHashCard());
  assert.equal(state.linkAnswered, true, 'the answered line replaces the card');
  assert.equal(state.idx, 0, 'the selection stays put');
  assert.deepEqual(calls.said, ['This request was already answered.']);
  assert.deepEqual(calls.toasts, []);
});

test('history and context rows call a recorded record-only answer Recorded', () => {
  const { context } = harness({});
  const source = sliceBetween('  const heading =', '  const ompsdkUri =');
  vm.runInContext(`${source}\nglobalThis.ui = { rowStatus };`, context);
  const recorded = context.ui.rowStatus({
    card: { id: 'f1', kind: 'finding', record_only: true, status: 'waiting' },
    swipe: { action: 'done', reason: 'recorded' },
  });
  assert.deepEqual(recorded.children, ['Recorded']);
  assert.equal(recorded.props['data-tone'], 'positive');
  const waiting = context.ui.rowStatus({
    card: { id: 'f2', kind: 'finding', status: 'waiting' },
    swipe: null,
  });
  assert.deepEqual(waiting.children, ['Waiting on you']);
  assert.equal(waiting.props['data-tone'], undefined, 'a waiting row keeps its plain label');
});

test('a record-only answer is reported as recorded, never launched', () => {
  const card = { ...recordCard, title: 'Davies: confirm scope' };
  const { context } = harness({ pending: null, drafts: new Map() });
  loadActions(context);
  assert.equal(context.resultMessage(card, 'answer', { option: 0, text: null }), 'Recorded Send · Davies: confirm scope');
  assert.equal(context.resultMessage(card, 'answer', { option: null, text: 'line one' }), 'Recorded line one · Davies: confirm scope');
});

test('typed words on a gated card are reported as a launch', () => {
  const card = { ...recordCard, title: 'Start?', gate: { dag: 'autorules-gate' } };
  const { context } = harness({ pending: null, drafts: new Map() });
  loadActions(context);
  assert.equal(context.resultMessage(card, 'answer', { option: 0, text: null, note: null }), 'Recorded Send · Start?');
  assert.equal(context.resultMessage(card, 'answer', { option: 0, text: null, note: 'once a week' }), 'Launching · Start?');
  assert.equal(context.resultMessage(card, 'answer', { option: null, text: 'Monday', note: null }), 'Launching · Start?');
});

