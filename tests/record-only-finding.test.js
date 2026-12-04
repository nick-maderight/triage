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
  const calls = { act: [], sheets: [], toasts: [], said: [], renders: [] };
  const context = vm.createContext({
    S: state,
    draft(card) {
      if (!state.drafts.has(card.id)) state.drafts.set(card.id, { other: '', note: '', open: false });
      return state.drafts.get(card.id);
    },
    answerable: () => true,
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
    location: { hash },
  });
  return { context, calls };
}

const recordCard = {
  id: 'urn:leadflow:one',
  kind: 'finding',
  record_only: true,
  options: [{ label: 'Send' }, { label: 'Hold' }],
};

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

test('the card hash selects its card, and a card no longer queued keeps its line in place', () => {
  const other = { id: 'urn:leadflow:two', kind: 'finding', record_only: true, options: [] };
  const state = { pending: null, cards: [recordCard, other], idx: 0, drafts: new Map() };
  const { context, calls } = harness(state, `#card=${encodeURIComponent(other.id)}`);
  vm.runInContext(
    `${['selectHashCard', 'answeredLinkView'].map(functionSource).join('\n')}\nglobalThis.ui = { selectHashCard, answeredLinkView };`,
    context,
  );
  context.ui.selectHashCard();
  assert.equal(state.idx, 1);
  assert.equal(state.linkAnswered, false);
  assert.equal(calls.renders[0].scroll, 0, 'the linked card opens at the top');

  context.location.hash = `#card=${encodeURIComponent('urn:leadflow:gone')}`;
  context.ui.selectHashCard();
  assert.equal(state.linkAnswered, true, 'the line replaces the card until the reader moves on');
  assert.equal(state.idx, 1, 'an unknown card leaves the selection alone');
  assert.deepEqual(calls.toasts, [], 'the notice is a line, not a toast');
  assert.deepEqual(calls.said, ['This request was already answered.']);
  const line = findNodes(context.ui.answeredLinkView(), (item) => item.tag === 'p')[0];
  assert.deepEqual(line.children, ['This request was already answered.']);
});
