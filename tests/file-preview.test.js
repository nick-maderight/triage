const assert = require('node:assert/strict');
const { execFile, spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { promisify } = require('node:util');
const vm = require('node:vm');

const triage = process.env.TRIAGE_BIN || path.resolve(__dirname, '../target/release/triage');
const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');

function waitForListening(child) {
  return new Promise((resolve, reject) => {
    let stderr = '';
    const timer = setTimeout(() => reject(new Error(`triage did not listen: ${stderr}`)), 10_000);
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (chunk) => {
      stderr += chunk;
      const match = stderr.match(/triage: listening on 127\.0\.0\.1:(\d+)/);
      if (!match) return;
      clearTimeout(timer);
      resolve(Number(match[1]));
    });
    child.once('error', reject);
    child.once('exit', (code) => reject(new Error(`triage exited before listening (code=${code}): ${stderr}`)));
  });
}

async function stopServer(child) {
  if (child.pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  child.kill('SIGTERM');
  await exited;
}

test('a finding posted with --file serves that file', async () => {
  const tempRoot = path.resolve(__dirname, '../target/tmp');
  fs.mkdirSync(tempRoot, { recursive: true });
  const scratch = fs.mkdtempSync(path.join(tempRoot, 'file-preview.'));
  const bin = path.join(scratch, 'bin');
  fs.mkdirSync(bin);
  for (const name of ['tmux', 'omp']) fs.writeFileSync(path.join(bin, name), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
  const csv = 'name,note\n"Ann, A","line one\nline two"\n';
  fs.writeFileSync(path.join(scratch, 'leads.csv'), csv);

  const env = {
    ...process.env,
    HOME: scratch,
    TMPDIR: scratch,
    PATH: `${bin}:${process.env.PATH || '/usr/bin:/bin'}`,
    XDG_CONFIG_HOME: path.join(scratch, 'config'),
    XDG_DATA_HOME: path.join(scratch, 'data'),
    XDG_STATE_HOME: path.join(scratch, 'state'),
  };
  const child = spawn(triage, ['serve', '--db', path.join(scratch, 'triage.db'), '--listen', '127.0.0.1:0'], {
    cwd: __dirname,
    env,
    stdio: ['ignore', 'ignore', 'pipe'],
  });

  try {
    const base = `http://127.0.0.1:${await waitForListening(child)}`;
    const { stdout } = await promisify(execFile)(
      triage,
      ['finding', '--source', 'urn:test:file-preview', '--id', 'f1', '--title', 'Review the batch', '--file', 'leads.csv'],
      { cwd: scratch, env: { ...env, TRIAGE_URL: base } },
    );
    const id = JSON.parse(stdout).card;
    const card = (await (await fetch(`${base}/v1/cards/${encodeURIComponent(id)}`)).json()).card;
    assert.deepEqual(card.files, [path.join(scratch, 'leads.csv')], 'a relative --file is stored as an absolute path');

    const response = await fetch(`${base}/v1/cards/${encodeURIComponent(id)}/files/0`);
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('content-type'), 'text/csv; charset=utf-8');
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
    assert.equal(await response.text(), csv);
  } finally {
    await stopServer(child);
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});

test('a delimited file parses quotes, breaks and a byte order mark', () => {
  const start = app.indexOf('  function parseDelimited'),
    end = app.indexOf('  async function fileView', start);
  assert.ok(start >= 0 && end > start, 'app.js holds the table functions');
  const context = vm.createContext({
    el: (tag, cls, ...children) => ({ tag, cls, children: children.flat(Infinity) }),
  });
  vm.runInContext(`${app.slice(start, end)}\nObject.assign(globalThis, { parseDelimited, tableView, FILE_ROWS });`, context);
  // Arrays from the vm context fail a strict comparison, and plain copies pass it.
  const parse = (text, sep = ',') => JSON.parse(JSON.stringify(context.parseDelimited(text, sep)));

  assert.deepEqual(parse('a,b\n"Ann, A",2\n'), [['a', 'b'], ['Ann, A', '2']], 'a quoted comma stays in its cell');
  assert.deepEqual(parse('a\n"one\ntwo"\n'), [['a'], ['one\ntwo']], 'a quoted line break stays in its cell');
  assert.deepEqual(parse('"say ""hi""",b'), [['say "hi"', 'b']], 'a doubled quote is one quote');
  assert.deepEqual(parse('5" pipe,b'), [['5" pipe', 'b']], 'a quote inside a bare cell is text');
  assert.deepEqual(parse('a,b\r\n1,\r\n'), [['a', 'b'], ['1', '']], 'CRLF ends a row and an empty last cell stays');
  assert.deepEqual(parse('\uFEFFname\nx'), [['name'], ['x']], 'the byte order mark is dropped');
  assert.deepEqual(parse('a\tb,c\n', '\t'), [['a', 'b,c']], 'a tab file splits on tabs only');

  const [, table] = context.tableView([['name'], ['x'], ['y']]);
  const rowsOf = (view) => view.children[0].children[1].children;
  assert.equal(rowsOf(table).map((row) => row.children[0].children[0]).join(), '1,2', 'data rows count from 1');
  const [meta, cut] = context.tableView([['name'], ...Array.from({ length: context.FILE_ROWS + 1 }, () => ['x'])]);
  assert.equal(rowsOf(cut).length, context.FILE_ROWS, 'a long file draws the first rows only');
  assert.match(meta.children[0], /first 5,000 shown/);
});
