const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function waitForListening(child, output, spawnError) {
  const deadline = Date.now() + 5_000;
  while (Date.now() < deadline) {
    if (spawnError()) throw spawnError();
    const address = output().match(/triage: listening on 127\.0\.0\.1:(\d+)/);
    if (address) return Number(address[1]);
    if (child.exitCode !== null) throw new Error(`triage exited before listening:\n${output()}`);
    await delay(20);
  }
  throw new Error(`triage did not listen:\n${output()}`);
}

async function waitForAsk(port, child, output) {
  const deadline = Date.now() + 5_000;
  let lastError;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw new Error(`triage exited before queuing the ask:\n${output()}`);
    try {
      const response = await fetch(`http://127.0.0.1:${port}/v1/queue`, {
        signal: AbortSignal.timeout(500),
      });
      if (response.ok) {
        const queue = await response.json();
        const card = queue.cards.find((item) => item.id === 'ask:%1:profile-call');
        if (card) return card;
      } else {
        lastError = new Error(`queue returned ${response.status}`);
      }
    } catch (error) {
      lastError = error;
    }
    await delay(50);
  }
  throw new Error(`profile transcript did not produce an ask card${lastError ? `: ${lastError.message}` : ''}\n${output()}`);
}

async function stop(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const closed = new Promise((resolve) => child.once('close', resolve));
  child.kill('SIGTERM');
  const forceKill = setTimeout(() => child.kill('SIGKILL'), 1_000);
  await closed;
  clearTimeout(forceKill);
}

test('transcript discovery follows the profile-selected omp config path', { timeout: 15_000 }, async () => {
  assert.ok(process.env.TRIAGE_BIN, 'set TRIAGE_BIN to the release binary');
  const scratch = fs.mkdtempSync(path.join(__dirname, '..', 'target', 'omp-profile-path-'));
  const home = path.join(scratch, 'home');
  const fakeBin = path.join(scratch, 'bin');
  const agentDir = path.join(scratch, 'profile-agent');
  const tty = '/dev/pts/987654321';
  const transcript = path.join(scratch, 'profile-session.jsonl');
  const portArg = '127.0.0.1:0';
  let child;

  try {
    fs.mkdirSync(home, { recursive: true });
    fs.mkdirSync(fakeBin, { recursive: true });
    fs.mkdirSync(path.join(agentDir, 'terminal-sessions'), { recursive: true });
    fs.writeFileSync(path.join(agentDir, 'terminal-sessions', 'pts-987654321'), `session\n${transcript}\n`);
    fs.writeFileSync(transcript, `${JSON.stringify({
      type: 'message',
      message: {
        role: 'assistant',
        content: [{
          type: 'toolCall',
          id: 'profile-call',
          name: 'ask',
          arguments: {
            questions: [{
              id: 'profile-question',
              question: 'Which agent profile is active?',
              options: [{ label: 'Profile-specific path' }],
              recommended: 0,
            }],
          },
        }],
      },
    })}\n`);
    fs.writeFileSync(path.join(fakeBin, 'omp'), [
      '#!/bin/sh',
      'if [ "${1-}" = config ] && [ "${2-}" = path ]; then',
      '  if [ "${OMP_PROFILE-}" = triage-test-profile ]; then',
      '    printf \'%s\\n\' "$OMP_PROFILE_AGENT_DIR"',
      '  else',
      '    printf \'%s\\n\' "$HOME/.omp/agent"',
      '  fi',
      '  exit 0',
      'fi',
      'exit 1',
      '',
    ].join('\n'), { mode: 0o755 });
    fs.writeFileSync(path.join(fakeBin, 'tmux'), [
      '#!/bin/sh',
      'if [ "${1-}" = list-panes ]; then',
      `  printf '%%1\\tπ ! asking\\tomp\\t${tty}\\tprofile-test:0.0\\t%s\\tprofile-test\\t80\\t24\\t%s\\t\\n' "$PWD" "$$"`,
      '  exit 0',
      'fi',
      'exit 1',
      '',
    ].join('\n'), { mode: 0o755 });

    let stderr = '';
    let spawnError;
    child = spawn(path.resolve(process.env.TRIAGE_BIN), [
      'serve', '--listen', portArg, '--db', path.join(scratch, 'triage.db'),
    ], {
      cwd: scratch,
      env: {
        ...process.env,
        HOME: home,
        OMP_PROFILE: 'triage-test-profile',
        OMP_PROFILE_AGENT_DIR: agentDir,
        PATH: `${fakeBin}:${process.env.PATH || '/usr/bin:/bin'}`,
        TMPDIR: scratch,
        XDG_CONFIG_HOME: path.join(home, 'xdg-config'),
        XDG_DATA_HOME: path.join(home, 'xdg-data'),
        XDG_STATE_HOME: path.join(home, 'xdg-state'),
        XDG_RUNTIME_DIR: path.join(scratch, 'runtime'),
      },
      stdio: ['ignore', 'ignore', 'pipe'],
    });
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (chunk) => { stderr += chunk; });
    child.on('error', (error) => { spawnError = error; });

    const port = await waitForListening(child, () => stderr, () => spawnError);
    const card = await waitForAsk(port, child, () => stderr);
    assert.equal(card.kind, 'ask');
    assert.equal(card.title, 'Which agent profile is active?');
  } finally {
    await stop(child);
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
