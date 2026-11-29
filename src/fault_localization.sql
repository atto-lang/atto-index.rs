WITH unique_tests AS (
 SELECT test_id FROM runtime.cov_runs WHERE map_id=?1
 GROUP BY test_id COLLATE BINARY HAVING COUNT(*)=1
), cohort AS (
 SELECT r.run_id,r.passed FROM runtime.cov_runs r
 JOIN unique_tests u ON r.test_id=u.test_id COLLATE BINARY
 WHERE r.map_id=?1 AND r.complete=1 AND r.lost_events='0'
 AND r.passed IN (0,1)
 AND NOT EXISTS(SELECT 1 FROM runtime.cov_hits h
      WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND h.count>=4294967295)
), totals AS (
 SELECT COUNT(*) AS n, COALESCE(SUM(CASE WHEN passed=0 THEN 1 ELSE 0 END),0) AS failures FROM cohort
), hits AS (
 SELECT h.ordinal, SUM(CASE WHEN c.passed=0 THEN 1 ELSE 0 END) AS ef,
 SUM(CASE WHEN c.passed=1 THEN 1 ELSE 0 END) AS ep
 FROM runtime.cov_hits h JOIN cohort c ON h.run_id=c.run_id
 WHERE h.map_id=?1 GROUP BY h.ordinal
)
SELECT s.ordinal,s.semantic_id,s.kind,s.file,s.line,s.column_no,
 COALESCE(h.ef,0),COALESCE(h.ep,0),t.failures,t.n-t.failures
 FROM runtime.cov_sites s CROSS JOIN totals t
 LEFT JOIN hits h ON h.ordinal=s.ordinal
 WHERE s.map_id=?1 ORDER BY s.ordinal
 LIMIT 20001
