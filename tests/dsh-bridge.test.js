const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const deploy = path.join(__dirname, '..', 'deploy');
const plugin = import(path.join(deploy, 'dsh-bridge.mjs'));
const QUESTIONS = [{ id: 'color', question: 'Which color?' }, { id: 'size', question: 'Which size?' }];

// Loads the plugin over stand-ins for the child's stdio. `sent` holds each frame it wrote and
// `hear` hands it bytes. The test runner reports over the same stdout. Its own writes pass on.
async function connected(t, services = {}) {
  const { apply } = await plugin,
    handlers = {},
    sent = [],
    write = process.stdout.write.bind(process.stdout);
  let hear;
  t.mock.method(process.stdout, 'write', (chunk, ...rest) =>
    String(chunk).startsWith('{"jsonrpc"') ? sent.push(JSON.parse(chunk)) : write(chunk, ...rest),
  );
  t.mock.method(process.stdin, 'on', (_, run) => { hear = run; });
  apply({ on: (name, run) => { handlers[name] = run; }, get: (name) => services[name] });
  return {
    handlers,
    sent,
    event: (type, data) => handlers['session/event']({ id: 'main' }, { type, data }),
    hear: (bytes) => hear(bytes),
    hearFrame: (frame) => hear(Buffer.from(`${JSON.stringify(frame)}\n`)),
    ask: (signal) => handlers['user-questions/request']({ agent: { session: { id: 'main' } }, questions: QUESTIONS, signal }, () => 'passed on'),
  };
}

const agents = (status, steered = []) => ({ agents: { roots: () => [{ session: { id: 'main' }, status, steer: (message) => steered.push(message) }] } });

test('the bridge is ready at the first event and forwards why each turn ended', async (t) => {
  const { event, sent } = await connected(t);
  assert.deepEqual(sent, [], 'nothing is read before the ACP connection has its stdin');
  const reason = { kind: 'error', error: { message: 'no route' } };
  event('turn/start', {});
  event('turn/end', { reason });
  assert.deepEqual(sent.map(({ method, params }) => [method, params]), [
    ['_triage/ready', {}],
    ['_triage/turn-end', { sessionId: 'main', reason }],
  ]);
});

test('an answer that arrives in pieces reaches its question by position', async (t) => {
  const { event, sent, hear, ask } = await connected(t);
  event('turn/start', {});
  const answered = ask(),
    asked = sent.at(-1);
  assert.equal(asked.method, '_triage/ask');
  assert.deepEqual(asked.params, { sessionId: 'main', id: asked.id, questions: QUESTIONS });
  const bytes = Buffer.from(`${JSON.stringify({ jsonrpc: '2.0', id: asked.id, result: { answers: [{ selected: ['Blue'] }, { selected: [], custom: 'größer' }] } })}\n`);
  // The cut falls inside a two-byte letter.
  const cut = bytes.indexOf('ö') + 1;
  hear(bytes.subarray(0, cut));
  hear(bytes.subarray(cut));
  assert.deepEqual(await answered, {
    answers: [{ selected: ['Blue'], id: 'color' }, { selected: [], custom: 'größer', id: 'size' }],
  });
  assert.deepEqual([sent.at(-1).method, sent.at(-1).params], ['_triage/closed', { sessionId: 'main', id: asked.id }]);
});

test('a message joins a running turn and takes the place of its open answer', async (t) => {
  const steered = [],
    { event, sent, hearFrame, ask } = await connected(t, agents('running', steered));
  event('turn/start', {});
  const answered = ask();
  hearFrame({ method: '_triage/steer', params: { sessionId: 'main', text: 'Use blue paint.', replyTo: 7 } });
  assert.deepEqual(steered[0].content, [{ type: 'text', text: 'Use blue paint.' }]);
  assert.deepEqual([sent.at(-1).id, sent.at(-1).result], [7, { steered: true }]);
  await assert.rejects(answered, /sent a message instead of an answer/);
  assert.equal(sent.at(-1).method, '_triage/closed');
});

test('a message to a session with no running turn is handed back', async (t) => {
  const { event, sent, hearFrame } = await connected(t, agents('idle'));
  event('turn/end', { reason: { kind: 'completed' } });
  for (const sessionId of ['main', 'another'])
    hearFrame({ method: '_triage/steer', params: { sessionId, text: 'Go on.', replyTo: 8 } });
  assert.deepEqual(sent.slice(-2).map((frame) => frame.result), [{ steered: false }, { steered: false }]);
});

test('allow bash moves the session to the human preset and reports whether it took', async (t) => {
  const set = [],
    { event, sent, hearFrame } = await connected(t, {
      agents: { roots: () => [{ session: { id: 'main' } }] },
      permissionPresets: { names: ['human'], set: (session, name) => set.push([session.id, name]) },
    });
  event('turn/start', {});
  hearFrame({ method: '_triage/allow_bash', params: { sessionId: 'main', replyTo: 9 } });
  assert.deepEqual(set, [['main', 'human']]);
  assert.deepEqual([sent.at(-1).id, sent.at(-1).result], [9, { allowed: true }]);
  hearFrame({ method: '_triage/allow_bash', params: { sessionId: 'missing', replyTo: 10 } });
  assert.deepEqual([sent.at(-1).id, sent.at(-1).result], [10, { allowed: false }]);
});

test('a stopped turn closes its question', async (t) => {
  const { event, sent, ask } = await connected(t),
    stop = new AbortController();
  event('turn/start', {});
  const answered = ask(stop.signal);
  stop.abort(new Error('stopped'));
  await assert.rejects(answered, /stopped/);
  assert.equal(sent.at(-1).method, '_triage/closed');
});

test('a session saved on a model the overlay lost moves to the default one', async (t) => {
  const { handlers } = await connected(t, {
    llm: { resolveModelInfo: async (provider) => assert.equal(provider, 'magpie') },
    agentDefaultModel: { currentSelection: () => 'default' },
  });
  for (const [provider, moved] of [['magpie-execution', ['default']], ['magpie', []]]) {
    const selected = [];
    await handlers['agent/created']({ agent: { model: { current: () => ({ provider, model: 'any' }), select: (choice) => selected.push(choice) } } });
    assert.deepEqual(selected, moved, provider);
  }
});

test('the overlay names one model everywhere and loads plugins that ship with it', () => {
  const overlay = JSON.parse(fs.readFileSync(path.join(deploy, 'dsh-models.patch.json'), 'utf8')),
    config = (id) => overlay.find((entry) => entry.id === id).config,
    { magpie, ...others } = config('llm-pi-ai').providers;
  assert.deepEqual(others, {});
  assert.equal(magpie.models.length, 1);
  const [{ id: model, contextWindow, maxTokens, reasoningEfforts }] = magpie.models;
  assert.ok(contextWindow > 3 * maxTokens, 'dsh has no room to compact');
  for (const row of ['agent-default-model', 'acp']) {
    assert.deepEqual([config(row).provider, config(row).model], ['magpie', model], row);
    assert.ok(reasoningEfforts[config(row).reasoningEffort], row);
  }
  const plugins = overlay.flatMap((entry) => entry.insert || []).map((row) => row.name);
  for (const file of plugins.filter((name) => name.startsWith('./'))) assert.ok(fs.existsSync(path.join(deploy, file)), file);
  assert.ok(plugins.includes('./dsh-bridge.mjs') && plugins.includes('@deepseek-ai/dsh-tool-ask-user'));
});
