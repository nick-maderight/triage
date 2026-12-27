const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const root = path.resolve(__dirname, '..');
const triage = process.env.TRIAGE_BIN || path.join(root, 'target', 'release', 'triage');
const app = fs.readFileSync(path.join(root, 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const source = app.match(new RegExp(`^  function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function unusedPort() {
  const reservation = net.createServer();
  await new Promise((resolve, reject) => {
    reservation.once('error', reject);
    reservation.listen(0, '127.0.0.1', resolve);
  });
  const port = reservation.address().port;
  await new Promise((resolve, reject) => {
    reservation.close((error) => (error ? reject(error) : resolve()));
  });
  return port;
}

async function waitForServer(child, origin) {
  const deadline = Date.now() + 30_000;
  let lastError;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw new Error(`triage exited before serving (${child.exitCode})`);
    try {
      const response = await fetch(`${origin}/v1/queue`, { signal: AbortSignal.timeout(5000) });
      await response.body?.cancel();
      if (response.ok) return;
      lastError = new Error(`GET /v1/queue returned ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(25);
  }
  throw new Error(`triage did not become ready: ${lastError?.message ?? 'timed out'}`);
}

async function stopServer(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  child.kill('SIGTERM');
  await Promise.race([exited, delay(1000)]);
  if (child.exitCode === null && child.signalCode === null) {
    child.kill('SIGKILL');
    await exited;
  }
}

async function postJson(url, value) {
  const response = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(value),
  });
  return { response, body: await response.json() };
}

async function getQueue(origin) {
  const response = await fetch(`${origin}/v1/queue`);
  assert.equal(response.status, 200);
  return response.json();
}

function element(tag, props = {}, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props,
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}

test('a deferred deep link stays deferred, then opens when a queue refresh activates it', async () => {
  const scratch = fs.mkdtempSync(path.join(__dirname, '..', 'target', 'deferred-deep-link-'));
  // The installed omp would log into the scratch HOME after the daemon stops and block its removal.
  fs.writeFileSync(path.join(scratch, 'omp'), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
  let child;
  try {
    const dbPath = path.join(scratch, 'triage.db');
    const port = await unusedPort();
    const origin = `http://127.0.0.1:${port}`;
    child = spawn(triage, ['serve', '--listen', `127.0.0.1:${port}`, '--db', dbPath], {
      cwd: root,
      env: {
        ...process.env,
        HOME: scratch,
        PATH: `${scratch}:${process.env.PATH || '/usr/bin:/bin'}`,
        TMPDIR: scratch,
        XDG_CONFIG_HOME: path.join(scratch, 'config'),
        XDG_DATA_HOME: path.join(scratch, 'data'),
        XDG_STATE_HOME: path.join(scratch, 'state'),
        XDG_RUNTIME_DIR: scratch,
      },
      stdio: 'ignore',
    });
    await waitForServer(child, origin);

    const ingested = await postJson(`${origin}/v1/ingest`, {
      specversion: '1.0',
      id: 'deferred-deep-link',
      source: 'urn:test:deferred-deep-link',
      type: 'triage.finding',
      data: {
        title: 'Deferred deep link',
        record_only: true,
        options: [{ label: 'Send' }],
      },
    });
    assert.equal(ingested.response.status, 202, JSON.stringify(ingested.body));
    const cardId = ingested.body.card;
    assert.equal(typeof cardId, 'string');

    const initialQueue = await getQueue(origin);
    const card = initialQueue.cards.find((item) => item.id === cardId);
    assert.ok(card, 'the ingested card starts in the queue');

    const later = await postJson(`${origin}/v1/cards/${encodeURIComponent(cardId)}/later`, {
      minutes: 60,
    });
    assert.equal(later.response.status, 200, JSON.stringify(later.body));

    const deferredQueue = await getQueue(origin);
    const deferred = deferredQueue.deferred?.find((item) => item.id === cardId);
    assert.ok(deferred, 'the queue exposes the future defer for a deep link');
    assert.ok(deferred.until_ms > Date.now());
    assert.equal(deferredQueue.cards.some((item) => item.id === cardId), false);

    const activeQueue = { ...deferredQueue, cards: [card], deferred: [] };
    const responses = [deferredQueue, activeQueue];
    const state = {
      cards: [],
      hidden: [],
      status: '',
      deferred: [],
      counts: {},
      version: -1,
      initialized: false,
      actionRevision: 0,
      idx: 0,
      shownId: undefined,
      drafts: new Map(),
      pending: null,
      inflight: new Set(),
      history: { loaded: false, error: null },
      refreshPromise: null,
      dirty: false,
      streamOpen: false,
      refreshRetryTimer: 0,
      refreshRetryDelay: 1000,
      linkPending: true,
      linkDeferred: null,
    };
    const announcements = [];

    let rendered;
    const main = { replaceChildren: (...children) => (rendered = children[0]) };
    const deferredLinkSource =
      app.match(/^  function deferredLinkView\([^\n]*\) \{[\s\S]*?^  \}/m)?.[0] ?? '';

    const context = vm.createContext({
      S: state,
      api: async () => responses.shift(),
      snapshot: () => ({ scroll: 20 }),
      byPriority: () => 0,
      countsFrom: (cards) => ({ finding: cards.length }),
      reloadIfStale: () => false,
      current: () => state.cards[state.idx] || null,
      $: (selector) => (selector === '#main' ? main : null),
      cardView: () => null,
      titleOf: () => '',
      emptyView: () => null,
      observeReports() {},
      updateClamps() {},
      restore() {},
      updateHeader() {},
      updateQueueLine() {},
      emptyHistory() {},
      announce: (message) => announcements.push(message),
      setConnection() {},
      h: element,
      el: element,
      showInbox() {},
      location: { hash: `#card=${encodeURIComponent(cardId)}` },
    });
    vm.runInContext(
      `${['setDeck', 'applyQueue', 'refresh', 'selectHashCard', 'answeredLinkView', 'render'].map(functionSource).join('\n')}\n${deferredLinkSource}\n` +
        'Object.assign(globalThis, { refresh });',
      context,
    );

    await context.refresh();
    assert.equal(state.linkAnswered, true);
    assert.equal(state.linkDeferred, deferred);
    assert.match(announcements.at(-1), /^This request is deferred until /);

    const status = rendered.children[0];
    assert.equal(status.props.role, 'status');
    assert.match(status.children.join(''), /^This request is deferred until /);

    await context.refresh();
    assert.equal(state.linkAnswered, false);
    assert.equal(state.linkDeferred, null);
    assert.equal(state.cards[state.idx].id, cardId);
  } finally {
    if (child) await stopServer(child);
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
test('a deep link to a deferred card announces its defer', () => {
  const deferred = { id: 'urn:test:later', until_ms: Date.UTC(2030, 0, 1) };
  const announcements = [];
  const context = vm.createContext({
    S: { cards: [], hidden: [], deferred: [deferred], initialized: true },
    location: { hash: `#card=${encodeURIComponent(deferred.id)}` },
    render() {},
    announce: (message) => announcements.push(message),
  });
  vm.runInContext(`${functionSource('selectHashCard')}\nglobalThis.selectHashCard = selectHashCard;`, context);

  context.selectHashCard();

  assert.deepEqual(announcements, [
    `This request is deferred until ${new Date(deferred.until_ms).toLocaleString()}.`,
  ]);
});

test('a deep link to a card the status filter holds back shows it and clears the filter', () => {
  const card = { id: 'urn:test:hidden', kind: 'finding' };
  const state = { cards: [], hidden: [card], status: 'Notice', deferred: [], initialized: true };
  const context = vm.createContext({
    S: state,
    location: { hash: `#card=${encodeURIComponent(card.id)}` },
    byPriority: () => 0,
    cardStatus: () => ({ label: 'Waiting on you' }),
    snapshot: () => ({}),
    render() {},
    announce() {},
  });
  vm.runInContext(
    `${functionSource('filterDeck')}\n${functionSource('selectHashCard')}\n` +
      'Object.assign(globalThis, { filterDeck, selectHashCard });',
    context,
  );

  context.selectHashCard();

  assert.equal(state.status, '');
  assert.deepEqual(Array.from(state.cards, (c) => c.id), [card.id]);
  assert.equal(state.idx, 0);
});
