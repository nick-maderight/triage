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

function queueHarness({ cards = [], idx = 0 }) {
  const state = {
      cards,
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
  vm.runInContext(`${functionSource('setDeck')}\n${functionSource('applyQueue')}\nglobalThis.applyQueue = applyQueue;`, context);
  return { state, update: (incoming) => context.applyQueue({ cards: incoming, version: 2 }) };
}

const info = (id, priority, created_ms) => ({ id, priority, created_ms, kind: 'info', title: id });
const deck = [1, 2, 3, 4, 5, 6].map((n) => info(`p3-${n}`, 3, n));
const ids = (state) => state.cards.map((card) => card.id);

test('a higher-priority arrival enters fifth without changing the shown card', () => {
  const { state, update } = queueHarness({ cards: deck });

  update([...deck, info('urgent', 1, 9)]);
  update([...deck, info('urgent', 1, 9)]);

  assert.deepEqual(ids(state), ['p3-1', 'p3-2', 'p3-3', 'p3-4', 'urgent', 'p3-5', 'p3-6']);
  assert.equal(state.idx, 0);
  assert.equal(state.shownId, 'p3-1');
});

test('an arrival stays four places below a card deep in the deck', () => {
  const { state, update } = queueHarness({ cards: deck, idx: 2 });

  update([...deck, info('urgent', 1, 9)]);

  assert.deepEqual(ids(state), ['p3-1', 'p3-2', 'p3-3', 'p3-4', 'p3-5', 'p3-6', 'urgent']);
  assert.equal(state.shownId, 'p3-3');
});

test('an arrival below the top four keeps its ranked place', () => {
  const low = info('p5', 5, 0),
    { state, update } = queueHarness({ cards: [...deck, low] });

  update([...deck, low, info('p3-7', 3, 7)]);

  assert.deepEqual(ids(state), ['p3-1', 'p3-2', 'p3-3', 'p3-4', 'p3-5', 'p3-6', 'p3-7', 'p5']);
});

test('the first queue loads in ranked order', () => {
  const { state, update } = queueHarness({});

  update([info('p3-2', 3, 2), info('urgent', 1, 9), info('p3-1', 3, 1)]);

  assert.deepEqual(ids(state), ['urgent', 'p3-1', 'p3-2']);
});
