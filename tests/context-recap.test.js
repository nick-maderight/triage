const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const source = app.match(/^  async function openContext\([^\n]*\) \{[\s\S]*?^  \}/m)?.[0];
assert.ok(source, 'app.js defines openContext');

// Runs the real openContext over canned daemon answers. A timer fires at once.
function open(answers, onAnswer = () => {}) {
  const calls = [],
    seen = [],
    body = { text: '', replaceChildren: (child) => (body.text = child?.text ?? '') },
    hint = { textContent: '' },
    dialog = { open: false },
    parts = { '#context': dialog, '#context-body': body, '#context-hint': hint },
    context = vm.createContext({
      S: { contextToken: 0, contextId: null },
      $: (selector) => parts[selector],
      enc: encodeURIComponent,
      el: (tag, cls, text) => ({ tag, cls, text }),
      md: (text) => text,
      showDialog: (d) => (d.open = true),
      announce() {},
      setTimeout: (done) => {
        seen.push([hint.textContent, body.text]);
        done();
      },
      api: async (url, payload) => {
        calls.push([payload ? 'POST' : 'GET', url]);
        const answer = answers[calls.length - 1];
        assert.ok(answer, 'openContext asked once too often');
        onAnswer(calls.length, dialog);
        if (answer instanceof Error) throw answer;
        return answer;
      },
    });
  vm.runInContext(`${source}\nglobalThis.openContext = openContext;`, context);
  return context.openContext('done:%5:a').then(() => ({ calls, seen, body, hint }));
}

const url = '/v1/cards/done%3A%255%3Aa/context';

test('Context posts once, then reads until the recap is written', async () => {
  const { calls, seen, body, hint } = await open([
    { running: true, body: '', error: null },
    { running: true, body: 'facts', error: null },
    { running: false, body: 'recap and facts', error: null },
  ]);
  assert.deepEqual(calls, [['POST', url], ['GET', url], ['GET', url]]);
  assert.deepEqual(seen, [['Reading the session…', ''], ['Writing the recap…', 'facts']]);
  assert.equal(body.text, 'recap and facts');
  assert.equal(hint.textContent, '');
});

test('a recap that failed keeps its facts and names the cause', async () => {
  const { body, hint } = await open([{ running: false, body: 'facts', error: 'omp: no model answered' }]);
  assert.equal(body.text, 'facts');
  assert.equal(hint.textContent, 'The recap could not be written: omp: no model answered');
});

test('a request that fails says so in the sheet', async () => {
  const { hint } = await open([new Error('daemon is away')]);
  assert.equal(hint.textContent, 'Context could not be loaded: daemon is away');
});

test('closing the sheet ends the reads', async () => {
  const running = { running: true, body: 'facts', error: null };
  const { calls } = await open([running, running, running], (count, dialog) => {
    if (count === 2) dialog.open = false;
  });
  assert.equal(calls.length, 2);
});
