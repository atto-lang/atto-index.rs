SELECT 'function',f.key,u.path FROM functions f JOIN units u ON f.unit_id=u.id
 WHERE f.key=?1 AND u.path=?2 AND f.line=?3 AND f.col=?4
UNION ALL SELECT 'binding',b.key,u.path FROM bindings b JOIN units u ON b.unit_id=u.id
 WHERE b.key=?1 AND u.path=?2 AND b.line=?3 AND b.col=?4
UNION ALL SELECT 'guard',g.key,u.path FROM guards g JOIN units u ON g.unit_id=u.id
 WHERE g.key=?1 AND u.path=?2 AND g.line=?3 AND g.col=?4
UNION ALL SELECT 'site',s.key,u.path FROM site_keys s JOIN units u ON s.unit_id=u.id
 WHERE s.key=?1 AND u.path=?2 AND s.line=?3 AND s.col=?4
LIMIT 2
