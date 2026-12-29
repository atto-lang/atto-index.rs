-- Enumerate compiler-issued static site keys on a slice line. Position
-- selects static context; runtime admission additionally requires the exact
-- key, unit, position, accepted owner, compatible kind and pinned map/run.
SELECT k.key,k.fn,k.col,f.coverage,s.ordinal,s.kind,h.count
FROM site_keys k JOIN units u ON u.id=k.unit_id
LEFT JOIN functions f ON f.key=k.fn AND f.unit_id=k.unit_id
LEFT JOIN runtime.cov_sites s ON s.map_id=?1 AND s.semantic_id=k.key
 AND s.file=u.path AND s.line=k.line AND s.column_no=k.col
 AND s.kind IN ('region','error') AND f.key IS NOT NULL AND f.rejected IS NULL AND u.outcome='accepted'
LEFT JOIN runtime.cov_hits h ON h.map_id=s.map_id AND h.ordinal=s.ordinal AND h.run_id=?2
WHERE u.path=?3 AND k.line=?4
ORDER BY k.key COLLATE BINARY LIMIT 33
