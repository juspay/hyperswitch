-- The v1 rows are kept, so application versions that still read them keep working.
INSERT INTO revenue_recovery_retry_stats (cluster_key, stats)
SELECT
    'v2|' || split_part(substr(cluster_key, 4), '/', 1) || '/UNK/UNK/UNK/UNK/UNK/UNK',
    stats
FROM revenue_recovery_retry_stats
WHERE cluster_key LIKE 'v1|%/UNK/UNK'
ON CONFLICT (cluster_key) DO NOTHING;
