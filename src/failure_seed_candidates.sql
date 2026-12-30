WITH unique_tests AS (
 SELECT test_id FROM runtime.cov_runs WHERE map_id=?1
 GROUP BY test_id COLLATE BINARY HAVING COUNT(*)=1
), cohort AS (
 SELECT r.run_id,r.passed FROM runtime.cov_runs r
 JOIN unique_tests u ON r.test_id=u.test_id COLLATE BINARY
 WHERE r.map_id=?1 AND r.complete=1 AND r.lost_events='0' AND r.passed IN (0,1)
 AND NOT EXISTS(SELECT 1 FROM runtime.cov_hits h WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND h.count>=4294967295)
), totals AS (
 SELECT COUNT(*) AS n,COALESCE(SUM(passed=0),0) AS failures,
 COALESCE(MAX(run_id=?2 AND passed=0),0) AS target_eligible FROM cohort
), hits AS (
 SELECT h.ordinal,SUM(c.passed=0) AS ef,SUM(c.passed=1) AS ep
 FROM runtime.cov_hits h JOIN cohort c ON c.run_id=h.run_id
 WHERE h.map_id=?1 GROUP BY h.ordinal
), candidates AS (
 SELECT s.ordinal,s.semantic_id,s.file,s.line,s.column_no,h.ef,h.ep
 FROM runtime.cov_sites s JOIN runtime.cov_hits target
 ON target.map_id=s.map_id AND target.ordinal=s.ordinal AND target.run_id=?2
 JOIN hits h ON h.ordinal=s.ordinal
 JOIN site_keys k ON k.key=s.semantic_id AND k.line=s.line AND k.col=s.column_no
 JOIN units u ON u.id=k.unit_id AND u.path=s.file AND u.outcome='accepted'
 JOIN functions f ON f.key=k.fn AND f.unit_id=k.unit_id AND f.rejected IS NULL
 WHERE s.map_id=?1 AND s.kind IN ('region','error') AND s.line>0 AND s.column_no>0
 AND target.count>0 AND target.count<4294967295
)
SELECT t.failures,t.n-t.failures,t.target_eligible,c.ordinal,c.semantic_id,c.file,c.line,c.column_no,c.ef,c.ep
FROM totals t LEFT JOIN candidates c ON t.target_eligible=1 AND t.failures>0 AND t.n>t.failures
ORDER BY c.ordinal LIMIT 20001
