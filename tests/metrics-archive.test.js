const assert = require('node:assert/strict');
const { execFileSync, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

const script = path.join(__dirname, '..', 'deploy', 'metrics-archive.sql');
const usesScript = path.join(__dirname, '..', 'deploy', 'uses.sql');

function workspace(t) {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'triage-metrics-archive-'));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  return {
    archive: (scrape) => {
      // DuckDB reads /dev/stdin from a file or a pipe. Node would pass a socket.
      const file = path.join(cwd, 'scrape.prom');
      fs.writeFileSync(file, scrape);
      const stdin = fs.openSync(file, 'r');
      try {
        return spawnSync('duckdb', ['-no-agent', '-bail', '-f', script, 'today.duckdb'], { cwd, stdio: [stdin, 'pipe', 'pipe'], encoding: 'utf8' });
      } finally {
        fs.closeSync(stdin);
      }
    },
    query: (sql) => JSON.parse(execFileSync('duckdb', ['-no-agent', '-json', '-c', sql, 'today.duckdb'], { cwd, encoding: 'utf8' }) || '[]'),
    uses: () => JSON.parse(execFileSync('duckdb', ['-no-agent', '-json', '-f', usesScript, 'today.duckdb'], { cwd, encoding: 'utf8' }) || '[]')
      .map(({ client, control, uses }) => ({ client, control, uses })),
    files: () => fs.readdirSync(path.join(cwd, 'archive'), { recursive: true }).filter((name) => name.endsWith('.parquet')).sort(),
  };
}

const scrape = (start, uses) => `# HELP triage_ui_events_total Controls used in the clients
# TYPE triage_ui_events_total counter
triage_ui_events_total{client="web",name="skip"} ${uses}
odd{reason="a \\"quoted\\", x=\\"y\\" \\\\ path",le="+Inf"} +Inf
triage_queue_deferred 0
process_start_time_seconds ${start}
`;

test('a scrape keeps every series with its labels, value and daemon start', (t) => {
  const { archive, query } = workspace(t);
  const run = archive(scrape(1798000000, 3));
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(
    query(`SELECT name, labels->>'client' AS client, labels->>'reason' AS reason, value::VARCHAR AS value,
             epoch(started)::BIGINT AS started FROM samples ORDER BY name`),
    [
      { name: 'odd', client: null, reason: 'a "quoted", x="y" \\ path', value: 'inf', started: 1798000000 },
      { name: 'process_start_time_seconds', client: null, reason: null, value: '1798000000.0', started: 1798000000 },
      { name: 'triage_queue_deferred', client: null, reason: null, value: '0.0', started: 1798000000 },
      { name: 'triage_ui_events_total', client: 'web', reason: null, value: '3.0', started: 1798000000 },
    ],
  );
});

test('a finished day moves to one Parquet file, and a run cut before its delete repeats safely', (t) => {
  const { archive, query, files } = workspace(t);
  assert.equal(archive(scrape(1798000000, 1)).status, 0);
  // The same control used once in each of two daemon runs, two days ago.
  const finishedDay = `INSERT INTO samples SELECT to_timestamp(epoch(now()) - 172800), to_timestamp(start), 'triage_ui_events_total',
    '{"client":"web","name":"skip"}', 1 FROM (VALUES (1797000000), (1797000500)) AS runs(start)`;
  query(finishedDay);
  assert.equal(archive(scrape(1798000000, 1)).status, 0);
  assert.equal(files().length, 1);
  query(finishedDay);
  assert.equal(archive(scrape(1798000000, 1)).status, 0);

  assert.equal(files().length, 1);
  assert.deepEqual(
    query(`SELECT count(*) AS rows, sum(uses) AS uses FROM (
             SELECT max(value) AS uses FROM 'archive/*/*.parquet' GROUP BY started, name, labels)`),
    [{ rows: 2, uses: 2 }],
  );
  assert.deepEqual(query('SELECT count(*) AS rows FROM samples WHERE epoch(ts) < epoch(now()) - 90000'), [{ rows: 0 }]);
  assert.deepEqual(query('SELECT count(DISTINCT ts) AS scrapes FROM samples'), [{ scrapes: 3 }]);
});

test('the usage query runs before the first Parquet file and adds the runs of the daemon after it', (t) => {
  const { archive, query, uses } = workspace(t);
  assert.equal(archive(scrape(1798000000, 2)).status, 0);
  assert.equal(archive(scrape(1798000000, 3)).status, 0);
  assert.deepEqual(uses(), [{ client: 'web', control: 'skip', uses: 3 }]);

  query(`INSERT INTO samples SELECT to_timestamp(epoch(now()) - 172800), to_timestamp(start), 'triage_ui_events_total',
    '{"client":"web","name":"skip"}', 1 FROM (VALUES (1797000000), (1797000500)) AS runs(start)`);
  assert.equal(archive(scrape(1798000000, 3)).status, 0);
  assert.deepEqual(uses(), [{ client: 'web', control: 'skip', uses: 2 }, { client: 'web', control: 'skip', uses: 3 }]);
});

test('a scrape that is empty or not metrics fails the run and stores nothing', (t) => {
  const { archive, query } = workspace(t);
  for (const page of ['', '<html>not metrics</html> at all\n']) assert.notEqual(archive(page).status, 0);
  assert.deepEqual(query('SELECT count(*) AS rows FROM samples'), [{ rows: 0 }]);
});
