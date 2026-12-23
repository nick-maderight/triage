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
const labelsStart = source.indexOf('  const STATUS_LABELS'),
  statusSource = source.slice(labelsStart, source.indexOf('  // A recorded record-only answer', labelsStart));

// Runs applyQueue, filterDeck and the status helpers on a fresh state.
function queueHarness({ cards = [], idx = 0 } = {}) {
  const state = {
      cards,
      hidden: [],
      status: '',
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
  vm.runInContext(
    `${statusSource}\n${functionSource('applyQueue')}\n${functionSource('filterDeck')}\n` +
      'globalThis.applyQueue = applyQueue; globalThis.filterDeck = filterDeck;',
    context,
  );
  return {
    state,
    update: (incoming) => context.applyQueue({ cards: incoming, version: 2 }),
    filter: (status) => context.filterDeck(status),
  };
}

const info = (id, extra = {}) => ({ id, kind: 'info', priority: 3, created_ms: 1, title: id, ...extra });
const report = (id, task, extra = {}) =>
  info(id, {
    status: 'complete',
    source: { uri: `ompsdk://session/${id}` },
    star: { task },
    ...extra,
  });
// Copies into arrays of this test's own, which `vm` results are not.
const ids = (list) => Array.from(list, (card) => card.id);

test('a Reading list card stays in the deck with the other cards', () => {
  const { state, update } = queueHarness();

  update([info('rl', { priority: 5 }), info('p3')]);

  assert.deepEqual(ids(state.cards).sort(), ['p3', 'rl']);
  assert.deepEqual(ids(state.hidden), []);
});

test('a finished Plan into + Fix report stays in the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into + Fix: wire the thing')]);

  assert.deepEqual(ids(state.cards), ['r1']);
});

test('a report with an open step stays in the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into + Fix: a', { star: { task: 'Plan into + Fix: a', action: 'Ship it' } })]);

  assert.deepEqual(ids(state.cards), ['r1']);
});

test('a status filter holds back the cards of other statuses', () => {
  const { state, update, filter } = queueHarness();
  update([info('done', { status: 'complete' }), info('open', { status: 'step-open' })]);

  filter('Step left open');

  assert.deepEqual(ids(state.cards), ['open']);
  assert.deepEqual(ids(state.hidden), ['done']);
  assert.equal(state.status, 'Step left open');
});

test('an arrival with another status stays out of the filtered deck', () => {
  const { state, update, filter } = queueHarness();
  update([info('open', { status: 'step-open' })]);
  filter('Step left open');

  update([info('open', { status: 'step-open' }), info('new', { status: 'complete' })]);

  assert.deepEqual(ids(state.cards), ['open']);
  assert.deepEqual(ids(state.hidden), ['new']);
});

test('the last card of the filtered status leaving clears the filter', () => {
  const { state, update, filter } = queueHarness();
  update([info('open', { status: 'step-open' }), info('done', { status: 'complete' })]);
  filter('Step left open');

  update([info('done', { status: 'complete' })]);

  assert.equal(state.status, '');
  assert.deepEqual(ids(state.cards), ['done']);
  assert.deepEqual(ids(state.hidden), []);
});

test('a filter on a status no card has deals every card', () => {
  const { state, update, filter } = queueHarness();
  update([info('a', { status: 'complete' }), info('b', { status: 'reply' })]);

  filter('Incomplete');

  assert.equal(state.status, '');
  assert.deepEqual(ids(state.cards).sort(), ['a', 'b']);
  assert.deepEqual(ids(state.hidden), []);
});
