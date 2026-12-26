-- Archives one scrape of GET /metrics, read from standard input. Today's samples collect in the
-- opened database. Each finished UTC day moves to one Parquet file under archive/.
SET threads = 1;
SET autoload_known_extensions = false;
CREATE TEMP MACRO utc_day(t) AS make_timestamp(epoch_us(t))::DATE;

CREATE TABLE IF NOT EXISTS samples (
    ts TIMESTAMPTZ, started TIMESTAMPTZ, name VARCHAR, labels JSON, value DOUBLE
);

-- A label set such as kind="ask",priority="1" becomes a JSON object. Both formats escape alike.
CREATE TEMP TABLE scrape AS
SELECT part.name,
       ('{' || regexp_replace(part.labels, '(\w+)=("(?:[^"\\]|\\.)*")', '"\1":\2', 'g') || '}')::JSON AS labels,
       part.value::DOUBLE AS value
FROM (
    SELECT regexp_extract(line, '^([a-zA-Z_:][a-zA-Z0-9_:]*)(?:\{(.*)\})? (\S+)$', ['name', 'labels', 'value']) AS part
    FROM read_csv('/dev/stdin', columns = {'line': 'VARCHAR'}, header = false, delim = chr(1), quote = '', escape = '')
    WHERE line NOT LIKE '#%'
);

-- The daemon answers with an empty page when it cannot encode its metrics. That run has to fail.
SET VARIABLE started = (
    SELECT if(count(*) = 0, error('the scrape holds no samples'), max(value) FILTER (name = 'process_start_time_seconds'))
    FROM scrape
);
INSERT INTO samples
SELECT now(), to_timestamp(getvariable('started')), name, labels, value FROM scrape;

-- One transaction gives both statements the same now(), which keeps midnight from splitting them.
-- A run cut after the COPY leaves its rows here, and the next run writes the same file again.
BEGIN;
COPY (
    SELECT *, utc_day(ts) AS day FROM samples WHERE utc_day(ts) < utc_day(now())
    ORDER BY name, labels, ts
) TO 'archive' (FORMAT parquet, COMPRESSION zstd, PARTITION_BY (day), OVERWRITE_OR_IGNORE);
DELETE FROM samples WHERE utc_day(ts) < utc_day(now());
COMMIT;
