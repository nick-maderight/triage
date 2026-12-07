const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const triageBin = process.env.TRIAGE_BIN || path.resolve(__dirname, '../target/release/triage');
const image = { media_type: 'image/png', data: 'iVBORw0KGgo=' };

function stopServer(child) {
  if (child.exitCode !== null || child.signalCode !== null || child.killed) return Promise.resolve();
  return new Promise((resolve) => {
    child.once('exit', resolve);
    child.once('close', resolve);
    if (!child.kill()) resolve();
  });
}

async function startServer(dbPath, extraEnv = {}) {
  const child = spawn(triageBin, ['serve', '--db', dbPath, '--listen', '127.0.0.1:0'], {
    env: { ...process.env, ...extraEnv },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  try {
    const baseUrl = await new Promise((resolve, reject) => {
      let settled = false;
      const finish = (error, url) => {
        if (settled) return;
        settled = true;
        clearTimeout(timeout);
        if (error) reject(error);
        else resolve(url);
      };
      const timeout = setTimeout(() => finish(new Error(`triage did not start: ${stderr}`)), 5000);
      child.stderr.setEncoding('utf8');
      child.stderr.on('data', (chunk) => {
        stderr += chunk;
        const match = stderr.match(/triage: listening on 127\.0\.0\.1:(\d+)/);
        if (match) finish(null, `http://127.0.0.1:${match[1]}`);
      });
      child.once('error', (error) => finish(error));
      child.once('exit', (code, signal) => finish(new Error(`triage exited before listening (${code ?? signal}): ${stderr}`)));
    });
    return { child, baseUrl };
  } catch (error) {
    await stopServer(child);
    throw error;
  }
}

function post(baseUrl, pathname, body) {
  return fetch(`${baseUrl}${pathname}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
}

async function ingestFinding(baseUrl, id, recordOnly) {
  const response = await post(baseUrl, '/v1/ingest', {
    specversion: '1.0',
    id,
    source: 'urn:test:bug-1-008',
    type: 'triage.finding',
    priority: 2,
    data: {
      title: id,
      record_only: recordOnly,
      options: [{ label: 'Keep' }],
    },
  });
  const body = await response.json();
  assert.equal(response.status, 202, JSON.stringify(body));
  return body.card;
}

async function answer(baseUrl, id, body) {
  const response = await post(baseUrl, `/v1/cards/${encodeURIComponent(id)}/answer`, body);
  return { status: response.status, body: await response.json() };
}

function uploadCount(directory) {
  try {
    return fs.readdirSync(directory).length;
  } catch (error) {
    if (error.code === 'ENOENT') return 0;
    throw error;
  }
}

test('answer image uploads follow card preflight and preserve handoffs', async (t) => {
  const scratch = fs.mkdtempSync(path.join(__dirname, '..', 'target', 'answer-upload-'));
  const tmuxBin = path.join(scratch, 'bin'),
    tmuxLog = path.join(scratch, 'tmux.log');
  fs.mkdirSync(tmuxBin);
  fs.writeFileSync(path.join(tmuxBin, 'tmux'), [
    '#!/bin/sh',
    'printf "%s\\n" "$*" >> "$TRIAGE_TMUX_LOG"',
    'case "$1" in',
    '  list-panes) exit 0 ;;',
    '  new-window) printf "%s\\n" "%42" ;;',
    '  set-option) echo "injected tag failure" >&2; exit 1 ;;',
    '  *) exit 0 ;;',
    'esac',
    '',
  ].join('\n'), { mode: 0o755 });
  let server;
  try {
    server = await startServer(path.join(scratch, 'triage.sqlite'), {
      PATH: `${tmuxBin}:${process.env.PATH || '/usr/bin:/bin'}`,
      TRIAGE_TMUX_LOG: tmuxLog,
    });
    const uploads = path.join(scratch, 'uploads');

    await t.test('a missing card does not store its image', async () => {
      const before = uploadCount(uploads);
      const result = await answer(server.baseUrl, 'missing-card', { option: 0, image });
      assert.equal(result.status, 404, JSON.stringify(result.body));
      assert.equal(uploadCount(uploads), before);
    });

    await t.test('record-only answers skip images', async () => {
      const id = await ingestFinding(server.baseUrl, 'record-only', true);
      const before = uploadCount(uploads);
      const result = await answer(server.baseUrl, id, { option: 0, image });
      assert.equal(result.status, 200, JSON.stringify(result.body));
      assert.equal(uploadCount(uploads), before);
    });

    await t.test('a failed answer removes its stored image', async () => {
      const id = await ingestFinding(server.baseUrl, 'invalid-answer', false);
      const before = uploadCount(uploads);
      const result = await answer(server.baseUrl, id, { option: 1, image });
      assert.equal(result.status, 422, JSON.stringify(result.body));
      assert.equal(result.body.error, 'finding option is out of range');
      assert.equal(uploadCount(uploads), before);
    });

    await t.test('an error after launch preserves the image handed to a pane', async () => {
      const id = await ingestFinding(server.baseUrl, 'launched-before-tag-error', false);
      const before = new Set(fs.readdirSync(uploads));
      const result = await answer(server.baseUrl, id, { option: 0, engine: 'omp', mode: 'goal', image });
      assert.equal(result.status, 422, JSON.stringify(result.body));
      assert.equal(result.body.error, 'injected tag failure');
      const created = fs.readdirSync(uploads).filter((name) => !before.has(name));
      assert.equal(created.length, 1);
      const imagePath = path.join(uploads, created[0]);
      assert.ok(fs.readFileSync(tmuxLog, 'utf8').includes(imagePath), 'the pane launch received this image path');
    });
  } finally {
    if (server) await stopServer(server.child);
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
