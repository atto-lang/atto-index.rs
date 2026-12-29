"""Finite independent oracle for exact-key static/runtime mapping."""
from itertools import product
from pathlib import Path
import sqlite3

root = Path(__file__).resolve().parent.parent
candidate = (root / 'src/coverage_site_candidates.sql').read_text()
annotation = (root / 'src/coverage_slice_sites.sql').read_text()
db = sqlite3.connect(':memory:')
db.executescript('''ATTACH ':memory:' AS runtime;
CREATE TABLE units(id INTEGER PRIMARY KEY,path TEXT,outcome TEXT);
CREATE TABLE functions(key TEXT PRIMARY KEY,unit_id INTEGER,line INTEGER,col INTEGER,rejected TEXT,coverage TEXT);
CREATE TABLE site_keys(key TEXT PRIMARY KEY,unit_id INTEGER,fn TEXT,line INTEGER,col INTEGER);
CREATE TABLE runtime.cov_sites(map_id TEXT,ordinal INTEGER,semantic_id TEXT,kind TEXT,file TEXT,line INTEGER,column_no INTEGER,PRIMARY KEY(map_id,ordinal));
CREATE TABLE runtime.cov_hits(map_id TEXT,ordinal INTEGER,run_id TEXT,count INTEGER,PRIMARY KEY(map_id,ordinal,run_id));
INSERT INTO units VALUES(1,'a.atto','accepted'),(2,'other.atto','accepted');
INSERT INTO site_keys VALUES('s',1,'f',1,2);
INSERT INTO runtime.cov_hits VALUES('other',0,'run',7),('map',0,'other_run',8);
''')
cases = 0
for accepted, owner, rejected, key, path, line, col, kind, mapped, hit in product(
        (False, True), (0,1,2), (False, True), ('s','other'), ('a.atto','b.atto'),
        (1,2), (2,3), ('region','error','branch'), (False,True), (False,True)):
    db.execute('UPDATE units SET outcome=? WHERE id=1', ('accepted' if accepted else 'rejected',))
    db.execute('DELETE FROM functions')
    if owner:
        db.execute('INSERT INTO functions VALUES(?,?,?,?,?,?)', ('f',owner,1,2,'bad' if rejected else None,'partial'))
    db.execute('DELETE FROM runtime.cov_sites')
    db.execute("DELETE FROM runtime.cov_hits WHERE map_id='map' AND run_id='run'")
    map_id = 'map' if mapped else 'other'
    db.execute('INSERT INTO runtime.cov_sites VALUES(?,0,?,?,?,?,?)', (map_id,key,kind,path,line,col))
    if hit:
        db.execute("INSERT INTO runtime.cov_hits VALUES('map',0,'run',3)")
    exact = accepted and owner == 1 and not rejected and key == 's' and path == 'a.atto' and line == 1 and col == 2 and kind in ('region','error')
    expected_candidate = [('site','s','a.atto')] if exact else []
    got = db.execute(candidate,(key,path,line,col,kind)).fetchall()
    if got != expected_candidate:
        raise AssertionError(('candidate',got,expected_candidate))
    expected_function = [('function','f','a.atto')] if accepted and owner == 1 and not rejected else []
    got = db.execute(candidate,('f','a.atto',1,2,'function')).fetchall()
    if got != expected_function:
        raise AssertionError(('function',got,expected_function))
    valid = exact and mapped
    expected = [('s','f',2,'partial' if owner == 1 else None,0 if valid else None,kind if valid else None,3 if valid and hit else None)]
    got = db.execute(annotation,('map','run','a.atto',1)).fetchall()
    if got != expected:
        raise AssertionError(('annotation',got,expected))
    cases += 1
print(f'PASS {cases} inventories, {cases*3} SQL comparisons')
