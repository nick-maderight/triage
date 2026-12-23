const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const start = app.indexOf('  const BOARD_OUTCOMES = ');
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

test('one hour with two outcomes is one dot whose count is the sum', () => {
  const result = board(
    [
      { hour_ms: hourAt(2026, 0, 15, 16), outcome: 'closed', count: 3 },
      { hour_ms: hourAt(2026, 0, 15, 16), outcome: 'dispatched', count: 2 },
    ],
    today,
  );
  assert.deepEqual(result.dots, [{ row: 13, hour: 16, count: 5 }]);
  assert.equal(result.max, 5);
  assert.deepEqual(result.outcomes, [
    ['closed', 3],
    ['dispatched', 2],
  ]);
});

test('a row before the 14-day window is dropped', () => {
  const result = board([{ hour_ms: hourAt(2025, 11, 31, 12), outcome: 'closed', count: 9 }], today);
  assert.deepEqual(result.dots, []);
  assert.equal(result.max, 0);
});

test('an empty list draws no dots and no outcomes', () => {
  assert.deepEqual(board([], today), { dots: [], outcomes: [], max: 0 });
});

test('midnight of today lands on the last row at hour 0', () => {
  const result = board([{ hour_ms: midnight(2026, 0, 15), outcome: 'later', count: 1 }], today);
  assert.deepEqual(result.dots, [{ row: 13, hour: 0, count: 1 }]);
});

test('the first day of the window is row 0 and today is row 13', () => {
  const result = board(
    [
      { hour_ms: midnight(2026, 0, 2), outcome: 'closed', count: 1 },
      { hour_ms: hourAt(2026, 0, 15, 9), outcome: 'pane', count: 4 },
    ],
    today,
  );
  assert.deepEqual(
    result.dots.map((d) => [d.row, d.hour, d.count]),
    [
      [0, 0, 1],
      [13, 9, 4],
    ],
  );
  assert.equal(result.max, 4);
  assert.deepEqual(result.outcomes, [['pane', 4]]);
});
