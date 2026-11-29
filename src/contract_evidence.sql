WITH site AS (
 SELECT ordinal FROM runtime.cov_sites WHERE map_id=?1 AND semantic_id=?2
), receipts AS (
 SELECT r.run_id,r.complete,r.passed,r.lost_events,
 EXISTS(SELECT 1 FROM runtime.cov_hits h WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND h.count>=4294967295) AS saturated,
 EXISTS(SELECT 1 FROM runtime.cov_hits h WHERE h.map_id=r.map_id AND h.run_id=r.run_id AND h.ordinal=s.ordinal AND h.count BETWEEN 1 AND 4294967294) AS hit,
 EXISTS(SELECT 1 FROM runtime.cov_assertions a WHERE a.map_id=r.map_id AND a.run_id=r.run_id AND a.ordinal=s.ordinal AND a.contract_id=?4 AND a.passed=1) AS named_pass,
 EXISTS(SELECT 1 FROM runtime.cov_assertions a WHERE a.map_id=r.map_id AND a.run_id=r.run_id AND a.passed=0) AS failed_assertion
 FROM runtime.cov_runs r CROSS JOIN site s WHERE r.map_id=?1 AND r.test_id=?3 LIMIT 10001
)
SELECT s.ordinal,COUNT(r.run_id),
 COALESCE(SUM(CASE WHEN r.complete=1 AND r.passed=1 AND r.lost_events='0' AND r.saturated=0 THEN 1 ELSE 0 END),0),
 COALESCE(SUM(r.hit),0),COALESCE(SUM(r.named_pass),0),COALESCE(SUM(r.failed_assertion),0)
 FROM site s LEFT JOIN receipts r ON 1=1 GROUP BY s.ordinal
