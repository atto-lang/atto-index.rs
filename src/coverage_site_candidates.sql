SELECT 'function',f.key,u.path FROM functions f JOIN units u ON f.unit_id=u.id
 WHERE f.key=?1 AND u.path=?2 AND f.line=?3 AND f.col=?4 AND ?5='function' AND f.rejected IS NULL AND u.outcome='accepted'
UNION ALL SELECT 'site',s.key,u.path FROM site_keys s JOIN units u ON s.unit_id=u.id
 JOIN functions f ON f.key=s.fn AND f.unit_id=s.unit_id
 WHERE s.key=?1 AND u.path=?2 AND s.line=?3 AND s.col=?4 AND ?5 IN ('region','error') AND f.rejected IS NULL AND u.outcome='accepted'
LIMIT 2
