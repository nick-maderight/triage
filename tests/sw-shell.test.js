const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const worker = fs.readFileSync(path.join(__dirname, '..', 'ui', 'sw.js'), 'utf8');
// The caches this worker replaces are the six versions before its own, so a version bump needs no
// edit here; the test still proves every one of them goes.
const version = worker.match(/const VERSION = '([^']+)'/)[1],
  older = Array.from(
    { length: 6 },
    (_, index) => `triage-shell-v${Number(version.match(/v(\d+)$/)[1]) - 6 + index}`,
  );

// Runs the worker's activate handler against open windows that may or may not answer its ping.
async function activate(windows) {
  const handlers = { activate: [], message: [] },
    deleted = [],
    timers = [],
    self = {
      addEventListener: (type, handler) => (handlers[type] ||= []).push(handler),
      removeEventListener: (type, handler) => {
        handlers[type] = (handlers[type] || []).filter((item) => item !== handler);
      },
      location: { origin: 'https://triage.test' },
      clients: { claim: async () => {}, matchAll: async () => windows },
    },
    caches = {
      keys: async () => [...older],
      delete: async (key) => deleted.push(key),
    },
    context = vm.createContext({
      self,
      caches,
      fetch() {},
      URL,
      setTimeout: (handler) => (timers.push(handler), 0),
    });
  vm.runInContext(worker, context);
  let pending;
  handlers.activate[0]({ waitUntil: (promise) => (pending = promise) });
  // Let activate send its pings before delivering delayed responses.
  for (let i = 0; i < 20 && !timers.length; i++) await Promise.resolve();
  for (const client of windows) {
    if (!client.answers) continue;
    if (client.delay) await new Promise((resolve) => setTimeout(resolve, client.delay));
    for (const handler of handlers.message)
      handler({ data: { type: 'triage-shell-pong' }, source: { id: client.id } });
  }
  timers.forEach((handler) => handler());
  await pending;
  return { deleted };
}

function window(id, url, answers, delay = 0) {
  const client = {
    id,
    url,
    answers,
    delay,
    posted: [],
    navigated: [],
    postMessage(message) {
      client.posted.push(message);
    },
    async navigate(target) {
      client.navigated.push(target);
    },
  };
  return client;
}


test('a delayed pong cannot make the worker navigate an unanswered tab', async () => {
  const delayed = window('delayed', 'https://triage.test/', true, 10),
    silent = window('silent', 'https://triage.test/?card=1', false),
    result = await activate([delayed, silent]);
  assert.deepEqual(result.deleted, older, 'every cache but the current one goes');
  assert.equal(delayed.posted[0].type, 'triage-shell-ping');
  assert.equal(silent.posted[0].type, 'triage-shell-ping');
  assert.deepEqual([delayed.navigated, silent.navigated], [[], []]);
});

test('a worker update leaves every tab that never answers open', async () => {
  const one = window('one', 'https://triage.test/?one', false),
    two = window('two', 'https://triage.test/?two', false),
    result = await activate([one, two]);
  assert.deepEqual(result.deleted, older, 'every cache but the current one goes');
  assert.deepEqual([one.navigated, two.navigated], [[], []], 'a missing pong is not proof the shell is stale');
});

test('a fetch keeps cache writes alive without delaying the network response', async () => {
  const handlers = { fetch: [] },
    request = { method: 'GET', url: 'https://triage.test/app.js' },
    response = { ok: true, clone: () => ({ cached: true }) };
  const reported = [];
  let rejectWrite,
    putCount = 0,
    lifetime;
  const write = new Promise((_, reject) => (rejectWrite = reject));
  const cache = {
    put: () => {
      putCount++;
      return write;
    },
    match: async () => null,
  };
  const self = {
    addEventListener: (type, handler) => (handlers[type] ||= []).push(handler),
    location: { origin: 'https://triage.test' },
  };
  const context = vm.createContext({
    self,
    caches: { open: async () => cache },
    fetch: async () => response,
    URL,
    Response: { error: () => ({}) },
    console: { error: (...args) => reported.push(args) },
  });
  vm.runInContext(worker, context);
  let responsePromise;
  handlers.fetch[0]({
    request,
    respondWith: (promise) => (responsePromise = promise),
    waitUntil: (promise) => (lifetime = promise),
  });
  let timer;
  const deadline = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error('fetch response waited for cache.put')), 1000);
  });
  let delivered;
  try {
    delivered = await Promise.race([responsePromise, deadline]);
  } finally {
    clearTimeout(timer);
  }
  assert.equal(delivered, response);
  assert.equal(putCount, 1);
  assert.equal(typeof lifetime?.then, 'function');
  const cacheError = new Error('cache unavailable');
  rejectWrite(cacheError);
  await assert.doesNotReject(lifetime);
  assert.equal(reported.length, 1);
  assert.equal(reported[0][0], 'service worker cache write failed');
  assert.equal(reported[0][1], cacheError);
});
