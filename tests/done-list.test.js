const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const vm = require('node:vm');
const test = require('node:test');

const source = readFileSync(join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const found = source.match(new RegExp(`^  function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(found, `app.js defines ${name}`);
  return found;
};
const comparatorStart = source.indexOf('  const byPriority ='),
  comparatorEnd = source.indexOf('  let serial =', comparatorStart),
  byPriority = vm.runInNewContext(
    `(() => { ${source.slice(comparatorStart, comparatorEnd)} return byPriority; })()`,
  );

// Runs applyQueue on a fresh state. A test sees the deck and the Done list that one queue made.
function queueHarness({ cards = [], idx = 0 } = {}) {
  const state = {
      cards,
      done: [],
      counts: {},
      version: 0,
      idx,
      shownId: cards[idx]?.id,
      drafts: new Map(),
      pending: null,
      initialized: true,
      history: { loaded: true, error: null },
      remoteSwapUntil: 0,
      advance: { until: 0, id: null, run: null },
      inflight: new Set(),
      direction: 1,
      actionRevision: 0,
    },
    context = vm.createContext({
      S: state,
      snapshot: () => ({}),
      byPriority,
      countsFrom: () => ({}),
      titleOf: (card) => card.title,
      $: () => ({ classList: { add() {} } }),
      render: () => {
        state.shownId = state.cards[state.idx]?.id;
      },
      updateHeader() {},
      updateQueueLine() {},
      emptyHistory() {},
      Date: { now: () => 1000 },
      window: { matchMedia: () => ({ matches: true }) },
    });
  vm.runInContext(`${functionSource('applyQueue')}\nglobalThis.applyQueue = applyQueue;`, context);
  return { state, update: (incoming) => context.applyQueue({ cards: incoming, version: 2 }) };
}

const info = (id, extra = {}) => ({ id, kind: 'info', priority: 3, created_ms: 1, title: id, ...extra });
const report = (id, task, extra = {}) =>
  info(id, {
    status: 'complete',
    source: { uri: `ompsdk://session/${id}` },
    star: { task },
    ...extra,
  });
const ids = (list) => list.map((card) => card.id);

test('a Reading list card leaves the deck for the Done list', () => {
  const { state, update } = queueHarness();

  update([info('rl', { priority: 5 }), info('p3')]);

  assert.deepEqual(ids(state.cards), ['p3']);
  assert.deepEqual(ids(state.done), ['rl']);
});

test('a finished Plan into + Fix report leaves the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into + Fix: wire the thing')]);

  assert.deepEqual(ids(state.cards), []);
  assert.deepEqual(ids(state.done), ['r1']);
});

test('a finished Plan into + Act report leaves the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into + Act: ship it')]);

  assert.deepEqual(ids(state.done), ['r1']);
});

test('a report with an open step stays in the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into + Fix: a', { star: { task: 'Plan into + Fix: a', action: 'Ship it' } })]);

  assert.deepEqual(ids(state.cards), ['r1']);
  assert.deepEqual(state.done, []);
});

test('a report whose session still queues a question stays in the deck', () => {
  const { state, update } = queueHarness();

  update([
    report('r1', 'Plan into + Fix: a'),
    { id: 'q1', kind: 'ask', priority: 2, created_ms: 3, source: { uri: 'ompsdk://session/r1' } },
  ]);

  assert.deepEqual(ids(state.cards), ['q1', 'r1']);
  assert.deepEqual(state.done, []);
});

test('a report that is not Plan into + Fix or Act stays in the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Investigate the bug')]);

  assert.deepEqual(ids(state.cards), ['r1']);
});

test('a card held in the Done list does not re-enter the deck on the next queue', () => {
  const { state, update } = queueHarness();

  update([info('rl', { priority: 5 }), info('p3')]);
  update([info('rl', { priority: 5 }), info('p3')]);

  assert.deepEqual(ids(state.cards), ['p3']);
  assert.deepEqual(ids(state.done), ['rl']);
});

test('a Done card that the queue no longer lists leaves the Done list', () => {
  const { state, update } = queueHarness();

  update([info('rl', { priority: 5 })]);
  update([]);

  assert.deepEqual(state.done, []);
});
