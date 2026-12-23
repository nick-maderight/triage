// The one-click suggestion on each card. quickOf in ui/app.js decides what it offers and which
// request it sends. These cases pin the verb, the body and the words beside the button.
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

const calls = [],
  drafts = {};
const context = vm.createContext({
  S: { pending: null, remoteSwapUntil: 0, sheetEngine: 'omp' },
  Date: { now: () => 1000 },
  draft: (c) => drafts[c.id] || (drafts[c.id] = { note: '', answers: [] }),
  act: (c, verb, body, source) => calls.push({ id: c.id, verb, body, source }),
  pick: (c, index) => calls.push({ id: c.id, pick: index }),
});
vm.runInContext(
  [
    slice('  const answerable =', '  const current ='),
    'const noteValue = (c) => draft(c).note.trim() || null;',
    ['optionTask', 'quickOf'].map(functionSource).join('\n'),
    'Object.assign(globalThis, { quickOf, optionTask });',
  ].join('\n'),
  context,
);
const { quickOf } = context;

const opt = (label, extra = {}) => ({ label, recommended: true, ...extra });
// Runs the suggestion and returns what it posted.
const runQuick = (card) => {
  calls.length = 0;
  quickOf(card).run();
  assert.equal(calls.length, 1, 'one request');
  return calls[0];
};

test('an alert finding whose direction asks for the fix runs Fix', () => {
  const card = {
    id: 'alert',
    kind: 'finding',
    source: { uri: 'urn:rule' },
    options: [opt('Investigate the alert', { direction: 'Ship the fix to production.' })],
  };
  assert.equal(quickOf(card).label, 'Plan into + Fix');
  const sent = runQuick(card);
  assert.equal(sent.verb, 'answer');
  assert.equal(sent.body.task, 'fix');
  assert.deepEqual(sent.body.answers, undefined, 'a plain finding sends its option');
  assert.equal(sent.body.option, 0);
});

test('a finding question keeps the answer already given', () => {
  const card = {
    id: 'questions',
    kind: 'finding',
    source: { uri: 'urn:rule' },
    questions: [{ options: [{ label: 'A' }, { label: 'B', recommended: true }] }],
  };
  drafts.questions = { note: '', answers: [{ option: 0 }] };
  const sent = runQuick(card);
  assert.deepEqual(sent.body.answers, [{ option: 0 }], 'the stored answer wins over the recommendation');
});

test('a step report on an ompsdk card names its engine and sends a new dispatch', () => {
  const card = { id: 'omp', kind: 'info', engine: 'ompsdk', source: { uri: 'ompsdk://session/s1' }, star: { action: 'Do X.' } };
  const sent = runQuick(card);
  assert.equal(sent.verb, 'dispatch-new');
  assert.equal(sent.body.engine, 'ompsdk');
  assert.equal(sent.body.task, 'act');
  assert.equal(sent.body.mode, 'plan-into');
});

test('a step report on a dsh card names its engine', () => {
  const card = { id: 'dsh', kind: 'info', engine: 'dsh', source: { uri: 'dsh://session/s2' }, star: { action: 'Do X.' } };
  assert.equal(runQuick(card).body.engine, 'dsh');
});

test('a typed note travels with the finished report suggestion', () => {
  drafts.noted = { note: '  check the tests  ', answers: [] };
  const card = { id: 'noted', kind: 'info', source: { uri: 'urn:job' }, star: { action: 'Do X.' } };
  assert.equal(runQuick(card).body.note, 'check the tests');
});

test('a finished report with no note sends no note', () => {
  const card = { id: 'plain', kind: 'info', source: { uri: 'urn:job' }, star: { action: 'Do X.' } };
  assert.equal(runQuick(card).body.note, null);
});

test('a warning notice without a step suggests Fix', () => {
  const card = { id: 'warn', kind: 'info', status: 'notice', level: 'warn', source: { uri: 'urn:job' } };
  assert.equal(quickOf(card).label, 'Plan into + Fix');
  assert.equal(runQuick(card).body.task, 'fix');
});

test('a record-only finding offers no suggestion', () => {
  const card = { id: 'record', kind: 'finding', record_only: true, source: { uri: 'urn:rule' }, options: [opt('Send')] };
  assert.equal(quickOf(card), null);
});

test('a finding with no recommended option offers no suggestion', () => {
  const card = { id: 'none', kind: 'finding', source: { uri: 'urn:rule' }, options: [{ label: 'Investigate it' }] };
  assert.equal(quickOf(card), null);
});

test('a read-only ask offers no suggestion', () => {
  const card = { id: 'readonly', kind: 'ask', answerable: false, source: { pane: '%1' }, options: [opt('Yes')] };
  assert.equal(quickOf(card), null);
});

test('an answerable ask runs its recommended option through pick', () => {
  const card = { id: 'ask', kind: 'ask', source: { pane: '%2' }, options: [{ label: 'No' }, opt('Yes')] };
  const quick = quickOf(card);
  assert.equal(quick.label, 'Yes');
  calls.length = 0;
  quick.run();
  assert.deepEqual(calls, [{ id: 'ask', pick: 1 }]);
});
