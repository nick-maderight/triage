WITH metrics AS (
    FROM samples UNION ALL BY NAME FROM 'archive/*/*.parquet'
), steps AS (
    SELECT ts, labels, value - lag(value, 1, 0) OVER (PARTITION BY started, name, labels ORDER BY ts) AS uses
    FROM metrics WHERE name = 'triage_ui_events_total'
)
SELECT ts::DATE AS day, labels->>'client' AS client, labels->>'name' AS control, sum(uses)::BIGINT AS uses
FROM steps GROUP BY ALL HAVING sum(uses) > 0 ORDER BY day, uses DESC;
