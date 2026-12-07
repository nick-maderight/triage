const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const triage = process.env.TRIAGE_BIN || path.resolve(__dirname, '../target/release/triage');
const delay = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

function waitForListening(child) {
  return new Promise((resolve, reject) => {
    let stderr = '';
    let settled = false;
    const finish = (error, port) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      child.off('error', onError);
      child.off('exit', onExit);
      if (error) reject(error);
      else resolve(port);
    };
    const onData = (chunk) => {
      if (settled) return;
      stderr += chunk;
      const match = stderr.match(/triage: listening on 127\.0\.0\.1:(\d+)/);
      if (match) finish(null, Number(match[1]));
    };
    const onError = (error) => finish(error);
    const onExit = (code, signal) => finish(new Error(`triage exited before listening (code=${code}, signal=${signal}): ${stderr}`));
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', onData);
    child.once('error', onError);
    child.once('exit', onExit);
    const timer = setTimeout(() => finish(new Error(`triage did not listen: ${stderr}`)), 10_000);
  });
}

async function waitForQueue(url, child) {
  const deadline = Date.now() + 10_000;
  let lastError;
  while (Date.now() < deadline) {
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(`triage exited before serving: code=${child.exitCode}, signal=${child.signalCode}`);
    }
    try {
      const response = await fetch(url);
      if (response.ok) return response.json();
      lastError = new Error(`GET /v1/queue returned ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(50);
  }
  throw new Error(`triage did not serve /v1/queue: ${lastError?.message || 'no response'}`);
}

async function stopServer(child) {
  if (child.pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  child.kill('SIGTERM');
  await exited;
}

test('ingest rejects unanswerable finding questions and invalid record_only flags, and defaults an omitted value to false', async () => {
  const tempRoot = path.resolve(__dirname, '../target/tmp');
  fs.mkdirSync(tempRoot, { recursive: true });
  const scratch = fs.mkdtempSync(path.join(tempRoot, 'record-only-ingest.'));
  const bin = path.join(scratch, 'bin');
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'tmux'), '#!/bin/sh\nexit 1\n', { mode: 0o755 });

  const child = spawn(
    triage,
    ['serve', '--db', path.join(scratch, 'triage.db'), '--listen', '127.0.0.1:0'],
    {
      cwd: __dirname,
      env: {
        ...process.env,
        HOME: scratch,
        TMPDIR: scratch,
        PATH: `${bin}:${process.env.PATH || '/usr/bin:/bin'}`,
        XDG_CONFIG_HOME: path.join(scratch, 'config'),
        XDG_DATA_HOME: path.join(scratch, 'data'),
        XDG_STATE_HOME: path.join(scratch, 'state'),
      },
      stdio: ['ignore', 'ignore', 'pipe'],
    },
  );

  try {
    const base = `http://127.0.0.1:${await waitForListening(child)}`;
    const queueUrl = `${base}/v1/queue`;
    const readQueue = async () => {
      const response = await fetch(queueUrl);
      assert.equal(response.status, 200);
      return response.json();
    };
    const postFinding = (id, data) => fetch(`${base}/v1/ingest`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        specversion: '1.0',
        id,
        source: 'urn:test:record-only-validation',
        type: 'triage.finding',
        data,
      }),
    });

    assert.deepEqual((await waitForQueue(queueUrl, child)).cards, []);
    const rejected = await postFinding('non-boolean-record-only', { title: 'Malformed flag', record_only: 'true' });
    const rejectedBody = await rejected.json();
    assert.equal(rejected.status, 400, JSON.stringify(rejectedBody));
    assert.deepEqual((await readQueue()).cards, []);

    const unanswerable = await postFinding('empty-options-question', {
      title: 'Unanswerable question',
      record_only: true,
      questions: [{ label: 'Decision', question: 'Which choice?', options: [], allow_other: false }],
    });
    const unanswerableBody = await unanswerable.json();
    assert.equal(unanswerable.status, 400, JSON.stringify(unanswerableBody));
    assert.deepEqual((await readQueue()).cards, []);
    const accepted = await postFinding('missing-record-only', { title: 'Default flag' });
    const receipt = await accepted.json();
    assert.equal(accepted.status, 202, JSON.stringify(receipt));
    assert.equal(receipt.stored, true);
    const cards = (await readQueue()).cards;
    assert.equal(cards.length, 1);
    assert.equal(cards[0].id, receipt.card);
    assert.deepEqual(cards[0].options, [{ label: 'Do as recommended', recommended: true }]);

  } finally {
    await stopServer(child);
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
