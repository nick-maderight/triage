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

    fs.writeFileSync(path.join(bin, 'omp'), [
      '#!/bin/sh',
      'printf "%s\\n" "$*" >> "$OMP_LOG"',
      'if [ "$1" = config ] && [ "$2" = path ]; then printf "%s\\n" "$HOME/.omp/agent"; fi',
      '',
    ].join('\n'), { mode: 0o755 });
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
