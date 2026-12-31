SELECT r.run_id,b.test_sha256,b.inventory_sha256,b.artifact_sha256
FROM runtime.cov_runs r
LEFT JOIN runtime.cov_run_bindings_v1 b ON b.run_id=r.run_id AND b.map_id=r.map_id
WHERE r.map_id=?1 AND r.test_id=?2
ORDER BY r.run_id COLLATE BINARY LIMIT 2
