SELECT s.ordinal,s.semantic_id,s.kind,s.file,s.line,s.column_no,l.count,r.count
 FROM runtime.cov_sites s
 LEFT JOIN runtime.cov_hits l ON l.map_id=s.map_id AND l.ordinal=s.ordinal AND l.run_id=?2
 LEFT JOIN runtime.cov_hits r ON r.map_id=s.map_id AND r.ordinal=s.ordinal AND r.run_id=?3
 WHERE s.map_id=?1 AND s.ordinal>?4
 AND (l.count IS NOT r.count)
 ORDER BY s.ordinal LIMIT ?5
