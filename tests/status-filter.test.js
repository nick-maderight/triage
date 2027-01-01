const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const vm = require('node:vm');
const test = require('node:test');

const source = readFileSync(join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const found = source.match(new RegExp(`^  (?:async )?function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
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

// Runs applyQueue, filterDeck, finishedCards, closeFinished, ackCards and the status helpers on a fresh state.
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
    requests = [],
    context = vm.createContext({
      S: state,
      snapshot: () => ({}),
      byPriority,
      countsFrom: () => ({}),
      closeCounts: () => {},
      settle: async (card, request) => {
        requests.push([card.id, request]);
      },
      api: (path, body) => ({ path, body }),
      enc: encodeURIComponent,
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
    `${statusSource}\n${functionSource('setDeck')}\n${functionSource('applyQueue')}\n${functionSource('filterDeck')}\n` +
      `${functionSource('finishedCards')}\n${functionSource('closeFinished')}\n${functionSource('ackCards')}\n` +
      'Object.assign(globalThis, { applyQueue, filterDeck, finishedCards, closeFinished, ackCards });',
    context,
  );
  return {
    state,
    requests,
    update: (incoming) => context.applyQueue({ cards: incoming, version: 2 }),
    filter: (status) => context.filterDeck(status),
    finished: () => Array.from(context.finishedCards()),
    close: () => context.closeFinished(),
    acknowledge: (cards) => context.ackCards(cards),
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

test('a finished Plan into report stays in the deck', () => {
  const { state, update } = queueHarness();

  update([report('r1', 'Plan into: wire the thing')]);

  assert.deepEqual(ids(state.cards), ['r1']);
});

test('a finished Plan into + Investigate report is not finished', async () => {
  const harness = queueHarness({ cards: [report('r1', 'Plan into + Investigate: wire the thing')] });

  assert.deepEqual(harness.finished(), []);
  await harness.close();
  assert.deepEqual(harness.requests, []);
  assert.deepEqual(ids(harness.state.cards), ['r1']);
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

test('closeFinished closes a finished report and leaves a Reading list card for its panel', async () => {
  const harness = queueHarness({
    cards: [info('rl', { priority: 5, source: { uri: 'upwork://list' } }), report('r1', 'Plan into + Fix: a')],
  });

  await harness.close();

  assert.deepEqual(
    harness.requests.map(([id, request]) => [id, request.path, JSON.stringify(request.body)]),
    [['r1', '/v1/cards/r1/close', '{}']],
  );
  assert.deepEqual(ids(harness.state.cards), ['rl']);
});

test('closeFinished leaves a finished card the filter holds back and sends nothing for a Reading list card', async () => {
  const harness = queueHarness();
  harness.update([info('rl', { priority: 5 }), report('r1', 'Plan into + Fix: a')]);
  harness.filter('Notice');

  await harness.close();

  assert.deepEqual(harness.requests, []);
  assert.deepEqual(ids(harness.state.cards), ['rl']);
  assert.deepEqual(ids(harness.state.hidden), ['r1']);
});

test('closing finished cards above and at the shown card shows the next one that stayed', async () => {
  const { state, close } = queueHarness({
    cards: [info('a'), report('r1', 'Plan into + Fix: a'), report('r2', 'Plan into + Fix: b'), info('b'), info('c')],
    idx: 2,
  });

  await close();

  assert.deepEqual(ids(state.cards), ['a', 'b', 'c']);
  assert.equal(state.shownId, 'b');
});

test('closing finished cards above the shown card keeps it on show', async () => {
  const { state, close } = queueHarness({
    cards: [report('r1', 'Plan into + Fix: a'), info('a'), info('b'), info('c')],
    idx: 2,
  });

  await close();

  assert.deepEqual(ids(state.cards), ['a', 'b', 'c']);
  assert.equal(state.shownId, 'b');
});

test('acknowledging a list from mid-deck shows the next card that stayed', async () => {
  const cards = [info('a'), info('rl1', { priority: 5 }), info('rl2', { priority: 5 }), info('b'), info('c')],
    { state, acknowledge } = queueHarness({ cards, idx: 2 });

  await acknowledge([cards[1], cards[2]]);

  assert.deepEqual(ids(state.cards), ['a', 'b', 'c']);
  assert.equal(state.shownId, 'b');
});

test('a finished report is not finished while its session asks a question', () => {
  const harness = queueHarness();
  harness.update([
    report('r1', 'Plan into + Fix: a'),
    info('q1', { kind: 'ask', source: { uri: 'ompsdk://session/r1' } }),
  ]);

  assert.deepEqual(
    harness.finished().map((card) => card.id),
    [],
  );
});
