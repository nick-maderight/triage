const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function waitForServer(child) {
  return new Promise((resolve, reject) => {
    let stderr = '';
    const timeout = setTimeout(() => reject(new Error(`triage did not start listening:\n${stderr}`)), 5000);
    const finish = (error, url) => {
      clearTimeout(timeout);
      if (error) reject(error);
      else resolve(url);
    };
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
      const address = stderr.match(/triage: listening on (127\.0\.0\.1:\d+)/)?.[1];
      if (address) finish(null, `http://${address}`);
    });
    child.once('error', (error) => finish(error));
    child.once('exit', (code, signal) => {
      finish(new Error(`triage exited before listening (code ${code}, signal ${signal}):\n${stderr}`));
    });
  });
}

async function stopServer(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  await new Promise((resolve) => {
    const timeout = setTimeout(() => child.kill('SIGKILL'), 1000);
    child.once('exit', () => {
      clearTimeout(timeout);
      resolve();
    });
    if (!child.kill('SIGTERM')) {
      clearTimeout(timeout);
      resolve();
    }
  });
}

function stubOmp(bin) {
  fs.writeFileSync(path.join(bin, 'omp'), [
    '#!/bin/sh',
    'printf "%s\\n" "$*" >> "$OMP_LOG"',
    'if [ "$1" = config ] && [ "$2" = path ]; then printf "%s\\n" "$HOME/.omp/agent"; fi',
    '',
  ].join('\n'), { mode: 0o755 });
}

test('service wake detection reads daemons from XDG_STATE_HOME', async () => {
  assert.ok(process.env.TRIAGE_BIN, 'TRIAGE_BIN points to the built triage binary');
  const tempBase = path.join(__dirname, '..', 'target', 'tmp');
  fs.mkdirSync(tempBase, { recursive: true });
  const root = fs.mkdtempSync(path.join(tempBase, 'xdg-state-daemons.'));
  let child;

  try {
    const home = path.join(root, 'home');
    const bin = path.join(root, 'bin');
    const stateHome = path.join(root, 'xdg-state');
    const temp = path.join(root, 'tmp');
    const session = '01a1b6cd-0000-7000-8000-000000000001';
    const transcript = path.join(root, `2026-11-07T16-18-24-308Z_${session}.jsonl`);
    const agent = path.join(home, '.omp', 'agent');
    const terminalSessions = path.join(agent, 'terminal-sessions');
    const tmuxLog = path.join(root, 'tmux.log');
    const ompLog = path.join(root, 'omp.log');
    const service = path.join(stateHome, 'omp', 'run', 'daemons', '0000000000000000', 'daemons', 'build');
    fs.mkdirSync(bin, { recursive: true });
    fs.mkdirSync(temp, { recursive: true });
    fs.mkdirSync(terminalSessions, { recursive: true });
    fs.mkdirSync(service, { recursive: true });

    stubOmp(bin);
    fs.writeFileSync(path.join(bin, 'tmux'), [
      '#!/bin/sh',
      'printf "%s\\n" "$1" >> "$TMUX_LOG"',
      'case "$1" in',
      '  list-panes) printf "%%12\\tπ > session\\tomp\\t/dev/pts/9012\\tsession:1.0\\t%s\\tsession\\t80\\t24\\t0\\t\\n" "$HOME" ;;',
      '  capture-pane) printf "A completed turn\\n" ;;',
      'esac',
      '',
    ].join('\n'), { mode: 0o755 });

    fs.writeFileSync(
      path.join(terminalSessions, 'pts-9012'),
      `session\n${transcript}\n`,
    );
    fs.writeFileSync(transcript, `${JSON.stringify({
      type: 'message',
      id: 'a1',
      message: {
        role: 'assistant',
        stopReason: 'stop',
        content: [{ type: 'text', text: 'Build still running.' }],
      },
    })}\n`);
    fs.writeFileSync(path.join(service, 'spec.json'), JSON.stringify({ name: 'build' }));
    fs.writeFileSync(path.join(service, 'meta.json'), JSON.stringify({
      daemon: { name: 'build', state: 'starting', owner: session, startedAt: Date.now() },
      completionEvents: true,
      pendingCompletions: [],
    }));

    child = spawn(process.env.TRIAGE_BIN, [
      'serve', '--db', path.join(root, 'triage.db'), '--listen', '127.0.0.1:0',
    ], {
      cwd: root,
      env: {
        HOME: home,
        PATH: `${bin}:${process.env.PATH || '/usr/bin:/bin'}`,
        TMPDIR: temp,
        XDG_STATE_HOME: stateHome,
        TMUX_LOG: tmuxLog,
        OMP_LOG: ompLog,
      },
      stdio: ['ignore', 'ignore', 'pipe'],
    });
    const url = await waitForServer(child);
    const deadline = Date.now() + 2500;
    let scannedPane = false;

    do {
      const response = await fetch(`${url}/v1/queue`);
      assert.equal(response.status, 200);
      const queue = await response.json();
      assert.deepEqual(queue.cards, [], 'the running supervised process keeps its reply unqueued');
      const tmuxCalls = fs.existsSync(tmuxLog) ? fs.readFileSync(tmuxLog, 'utf8') : '';
      const ompCalls = fs.existsSync(ompLog) ? fs.readFileSync(ompLog, 'utf8') : '';
      scannedPane ||= tmuxCalls.includes('list-panes') && ompCalls.includes('config path');
      await sleep(100);
    } while (Date.now() < deadline);

    assert.ok(scannedPane, 'the pane tracker read the omp transcript');
  } finally {
    if (child) await stopServer(child);
    fs.rmSync(root, { recursive: true, force: true });
  }
});

async function waitFor(description, check, timeoutMs = 10000) {
  const deadline = Date.now() + timeoutMs;
  do {
    const value = await check();
    if (value) return value;
    await sleep(50);
  } while (Date.now() < deadline);
  assert.fail(`timed out waiting for ${description}`);
}

test('interactive replies stay in the inbox without typing into either pane', async () => {
  assert.ok(process.env.TRIAGE_BIN, 'TRIAGE_BIN points to the built triage binary');
  const root = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'quiet-omp-'));
  const bin = path.join(root, 'bin');
  const home = path.join(root, 'home');
  const crumbs = path.join(home, '.omp', 'agent', 'terminal-sessions');
  const empty = '──────\n  ←←  \n──────\n';
  const manual = 'done:%12:manual';
  const brief = 'done:%13:brief';
  let child, url;

  function append(pane, id, role, text) {
    const message = { role, content: [{ type: 'text', text }] };
    if (role === 'assistant') message.stopReason = 'stop';
    fs.appendFileSync(path.join(root, `${pane}.jsonl`), `${JSON.stringify({ type: 'message', id, message })}\n`);
  }
  async function start() {
    child = spawn(process.env.TRIAGE_BIN, [
      'serve', '--db', path.join(root, 'triage.db'), '--listen', '127.0.0.1:0',
      '--ompsdk-socket', path.join(root, 'unused.sock'),
    ], {
      cwd: root, stdio: ['ignore', 'ignore', 'pipe'],
      env: {
        HOME: home, TMPDIR: root, PATH: `${bin}:${process.env.PATH}`,
        XDG_CONFIG_HOME: path.join(root, 'config'), XDG_DATA_HOME: path.join(root, 'data'),
        XDG_CACHE_HOME: path.join(root, 'cache'), XDG_STATE_HOME: path.join(root, 'state'),
        XDG_RUNTIME_DIR: root, OMP_LOG: path.join(root, 'omp.log'),
      },
    });
    url = await waitForServer(child);
  }
  async function queue() {
    const res = await fetch(`${url}/v1/queue`, { signal: AbortSignal.timeout(30_000) });
    assert.equal(res.status, 200);
    return (await res.json()).cards;
  }
  const calls = () => fs.readFileSync(path.join(root, 'tmux.log'), 'utf8').trimEnd().split('\n').filter(Boolean).map(line => JSON.parse(line));
  const writes = () => calls().filter(([verb]) => /^(send-keys|new-window|kill-pane|set-option|switch-client)$|^select-/.test(verb));
  async function pollTwice() {
    const polls = () => calls().filter(([verb]) => verb === 'list-panes').length;
    const before = polls();
    // The third list-panes call marks the end of the second poll.
    await waitFor('two more tmux polls', () => polls() >= before + 3);
  }

  try {
    fs.mkdirSync(bin);
    fs.mkdirSync(crumbs, { recursive: true });
    stubOmp(bin);
    fs.writeFileSync(path.join(root, 'tmux.log'), '');
    fs.writeFileSync(path.join(bin, 'tmux'), [
      '#!/bin/sh',
      `jq -cn --args '$ARGS.positional' -- "$@" >> tmux.log || exit 1`,
      'case "$1" in',
      '  list-panes) cat panes ;;',
      '  capture-pane) while [ "$1" != -t ]; do shift || exit 1; done; cat "screen$2" ;;',
      'esac',
      '',
    ].join('\n'), { mode: 0o755 });
    for (const n of [12, 13]) {
      fs.writeFileSync(path.join(crumbs, `pts-90${n}`), `session\n${path.join(root, `%${n}.jsonl`)}\n`);
      fs.writeFileSync(path.join(root, `screen%${n}`), empty);
      fs.appendFileSync(path.join(root, 'panes'), `%${n}\tπ > session\tomp\t/dev/pts/90${n}\tsession:${n}.0\t${home}\tsession\t80\t24\t0\t\n`);
    }
    append('%12', 'q1', 'user', 'Which file should I read?');
    append('%12', 'manual', 'assistant', 'Read the index.');
    append('%13', 'q2', 'user', 'Read triage/briefs/triage-brief-1.md');
    append('%13', 'brief', 'assistant', 'The index is available.');

    await start();
    const initial = await waitFor('both reply cards', async () => {
      const cards = await queue();
      return [manual, brief].every(id => cards.some(c => c.id === id)) && cards;
    }, 45000);
    await pollTwice();
    assert.deepEqual(writes(), [], 'unsolicited tmux command');
    assert.match(fs.readFileSync(path.join(root, 'report-format.md'), 'utf8'), /ENVOY_STATUS: complete/, 'the daemon writes the format file at startup');
    assert.equal(initial.length, 2);
    for (const [id, badge, text] of [[manual, 'reply', 'Read the index.'], [brief, 'no-final-report', 'The index is available.']]) {
      const card = initial.find(c => c.id === id);
      assert.equal(card.status, badge);
      assert.equal(card.title, text);
      assert.equal(card.body, text);
      assert.equal(card.report_due, true);
    }
    await stopServer(child);
    await start();
    await pollTwice();
    assert.deepEqual(writes(), [], 'restart must not request reports on old cards');
    assert.deepEqual(await queue(), initial);

    const screen = path.join(root, 'screen%13');
    const request = () => fetch(`${url}/v1/cards/${encodeURIComponent(brief)}/report`, {
      method: 'POST', signal: AbortSignal.timeout(30_000),
    });
    fs.writeFileSync(screen, empty.replace('  ←←  ', 'my unfinished prompt'));
    const refused = await request();
    assert.equal(refused.status, 422);
    assert.match(await refused.text(), /editor is not empty/);
    assert.deepEqual(await queue(), initial);
    assert.deepEqual(writes(), []);
    fs.writeFileSync(screen, empty);
    await pollTwice();
    assert.deepEqual(writes(), [], 'a refused request must not run later');

    assert.equal((await request()).status, 200);
    const sent = writes();
    assert.equal(sent.length, 2);
    const [literal, enter] = sent;
    assert.deepEqual(literal.slice(0, -1), ['send-keys', '-t', '%13', '-l', '--']);
    assert.match(literal.at(-1), /needs a final report\./);
    assert.ok(literal.at(-1).includes(path.join(root, 'report-format.md')));
    assert.deepEqual(enter, ['send-keys', '-t', '%13', 'Enter']);
    assert.equal((await request()).status, 409);
    assert.deepEqual(writes(), sent);

    append('%13', 'report', 'assistant', 'ENVOY_STATUS: complete\n\nR: Checked the index.');
    const report = await waitFor('the requested report', async () => (await queue()).find(c => c.id === 'done:%13:report'));
    assert.equal(report.status, 'complete');
    assert.equal(report.body, 'R: Checked the index.');
    append('%13', 'follow-up', 'user', 'Which entry?');
    append('%13', 'answer', 'assistant', 'The first entry.');
    const answer = 'done:%13:answer';
    await waitFor('the typed follow-up', async () => (await queue()).some(c => c.id === answer));
    await pollTwice();
    const cards = await queue();
    assert.deepEqual(cards.map(c => c.id).sort(), [manual, answer]);
    assert.equal(cards.find(c => c.id === answer).status, 'reply');
    assert.equal(cards.find(c => c.id === answer).body, 'The first entry.');
    assert.deepEqual(writes(), sent, 'a follow-up must not cause more input');
  } finally {
    if (child) await stopServer(child);
    fs.rmSync(root, { recursive: true, force: true });
  }
});
