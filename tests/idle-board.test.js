const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const start = app.indexOf('  const DAY_NAMES = ');
const end = app.indexOf('  function emptyView() {', start);
assert.ok(start >= 0 && end > start, 'app.js defines the idle board');

const context = vm.createContext({ Date });
vm.runInContext(`${app.slice(start, end)}\nObject.assign(globalThis, { idleBoard });`, context);
// Results come from the vm context. JSON copies them into this context for comparison.
const board = (hours, dayStart) => JSON.parse(JSON.stringify(context.idleBoard(hours, dayStart)));

const midnight = (y, m, d) => new Date(y, m, d, 0, 0, 0, 0).getTime();
const hourAt = (y, m, d, h) => new Date(y, m, d, h, 0, 0, 0).getTime();

// Today is 15 January 2026 in local time. The window runs from 2 January through today.
const today = midnight(2026, 0, 15);

test('two outcomes in one hour sum into one cell', () => {
  const result = board(
    [
      { hour_ms: hourAt(2026, 0, 15, 16), outcome: 'closed', count: 3 },
      { hour_ms: hourAt(2026, 0, 15, 16), outcome: 'dispatched', count: 2 },
    ],
    today,
  );
  assert.equal(result.rows[13][16], 5);
  assert.equal(result.max, 5);
  assert.equal(result.rowTotals[13], 5, 'the day total sums every hour of its row');
});

test('midnight of 2 January is row 0 hour 0, midnight today is row 13 hour 0', () => {
  const result = board(
    [
      { hour_ms: midnight(2026, 0, 2), outcome: 'closed', count: 1 },
      { hour_ms: midnight(2026, 0, 15), outcome: 'later', count: 4 },
    ],
    today,
  );
  assert.equal(result.rows[0][0], 1);
  assert.equal(result.rows[13][0], 4);
  assert.equal(result.max, 4);
});

test('a row before the 14-day window is dropped', () => {
  const result = board([{ hour_ms: hourAt(2026, 0, 1, 12), outcome: 'closed', count: 9 }], today);
  assert.equal(result.max, 0);
});

test('a row after today is dropped', () => {
  const result = board([{ hour_ms: hourAt(2026, 0, 16, 12), outcome: 'closed', count: 9 }], today);
  assert.equal(result.max, 0);
});

test('an empty list draws nothing', () => {
  assert.equal(board([], today).max, 0);
});

test('stray night cards are cut from the edges while today has none there', () => {
  const result = board(
    [
      { hour_ms: hourAt(2026, 0, 14, 6), outcome: 'closed', count: 20 },
      { hour_ms: hourAt(2026, 0, 14, 12), outcome: 'closed', count: 300 },
      { hour_ms: hourAt(2026, 0, 14, 22), outcome: 'closed', count: 20 },
      { hour_ms: hourAt(2026, 0, 10, 2), outcome: 'closed', count: 1 },
    ],
    today,
  );
  assert.deepEqual([result.from, result.to], [6, 22]);
});

test('a card handled today at night keeps its hour on the board', () => {
  const result = board(
    [
      { hour_ms: hourAt(2026, 0, 15, 2), outcome: 'closed', count: 1 },
      { hour_ms: hourAt(2026, 0, 15, 23), outcome: 'closed', count: 1 },
      { hour_ms: hourAt(2026, 0, 15, 12), outcome: 'closed', count: 300 },
    ],
    today,
  );
  assert.deepEqual([result.from, result.to], [2, 23]);
});
