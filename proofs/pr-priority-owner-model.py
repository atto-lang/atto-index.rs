"""Execute production SQL against a finite independent owner/kind oracle."""
import itertools
import pathlib
import sqlite3

sql = (pathlib.Path(__file__).resolve().parents[1] / 'src/pr_priority_candidates.sql').read_text()
link_sql = (pathlib.Path(__file__).resolve().parents[1] / 'src/coverage_site_candidates.sql').read_text()
db = sqlite3.connect(':memory:')
db.executescript('''CREATE TABLE units(id INTEGER PRIMARY KEY,path TEXT,outcome TEXT NOT NULL);
INSERT INTO units VALUES(1,'a.atto','accepted'),(2,'b.atto','accepted');
CREATE TABLE functions(key TEXT,unit_id INT,line INT,col INT,rejected TEXT);
CREATE TABLE site_keys(key TEXT,unit_id INT,line INT,col INT,fn TEXT);''')
# Each row may be absent, exact, wrong unit, wrong position, or rejected.
variants = [None, (1,1,1,None), (2,1,1,None), (1,2,1,None), (1,1,2,None), (1,1,1,'rejected')]
sites = [None, (1,1,1,'owner'), (2,1,1,'owner'), (1,2,1,'owner'), (1,1,2,'owner'), (1,1,1,'missing')]
mutants = [sql.replace(" AND u.outcome='accepted'", ''),
           sql.replace(" AND f.rejected IS NULL", ''),
           sql.replace(' AND f.unit_id=s.unit_id', ''),
           sql.replace(" AND ?5='function'", ''),
           sql.replace(" AND ?5 IN ('region','error')", ''),
           sql.replace(' AND s.line=?3 AND s.col=?4', ''),
           sql.replace(' AND f.line=?3 AND f.col=?4', '')]
counts = [0]*len(mutants)
cases = 0
for entry, owner, other, site, kind, outcome in itertools.product(variants, variants, variants, sites, ['function','region','error','branch'], ['accepted','rejected']):
    db.execute('UPDATE units SET outcome=? WHERE id=1',(outcome,))
    db.execute('DELETE FROM functions'); db.execute('DELETE FROM site_keys')
    for key, row in [('key',entry),('owner',owner),('owner',other)]:
        if row is not None: db.execute('INSERT INTO functions VALUES(?,?,?,?,?)',(key,*row))
    if site is not None: db.execute('INSERT INTO site_keys VALUES(?,?,?,?,?)',('key',*site))
    expected = []
    if kind == 'function' and entry == (1,1,1,None): expected.append(('function','key'))
    if kind in ('region','error') and site == (1,1,1,'owner'):
        for row in (owner,other):
            if row is not None and row[0] == 1 and row[3] is None: expected.append(('site','owner'))
    if outcome != 'accepted': expected = []
    args = ('key','a.atto',1,1,kind)
    actual = db.execute(sql,args).fetchall()
    linked = db.execute(link_sql,args).fetchall()
    # Both production SQL paths must make identical match/ambiguity decisions.
    # In this finite fixture all matching region/error candidates have owner "owner".
    projected = [(k, key if k == 'function' else 'owner') for k,key,unit in linked]
    if sorted(projected) != sorted(actual): raise AssertionError((entry,owner,other,site,kind,projected,actual))
    if sorted(actual) != sorted(expected): raise AssertionError((entry,owner,other,site,kind,actual,expected))
    for i, mutant in enumerate(mutants):
        counts[i] += sorted(db.execute(mutant,args).fetchall()) != sorted(expected)
    cases += 1
if not all(counts): raise AssertionError(counts)
print(f'{cases} actual SQL cases passed; mutation counterexamples {counts}')
