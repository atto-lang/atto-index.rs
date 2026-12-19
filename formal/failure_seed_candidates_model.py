import sqlite3,itertools
from pathlib import Path
sql=Path(__file__).resolve().parent.parent.joinpath('src','failure_seed_candidates.sql').read_text()
db=sqlite3.connect(':memory:');db.executescript('''ATTACH ':memory:' AS runtime;
CREATE TABLE runtime.cov_runs(run_id TEXT PRIMARY KEY,map_id TEXT,test_id TEXT,complete INTEGER,passed INTEGER,lost_events TEXT);
CREATE TABLE runtime.cov_hits(run_id TEXT,map_id TEXT,ordinal INTEGER,count INTEGER,PRIMARY KEY(run_id,map_id,ordinal));
CREATE TABLE runtime.cov_sites(map_id TEXT,ordinal INTEGER,semantic_id TEXT,file TEXT,line INTEGER,column_no INTEGER,kind TEXT,PRIMARY KEY(map_id,ordinal));
CREATE TABLE units(id INTEGER PRIMARY KEY,path TEXT,outcome TEXT);
CREATE TABLE functions(key TEXT PRIMARY KEY,unit_id INTEGER,rejected TEXT);
CREATE TABLE site_keys(key TEXT PRIMARY KEY,fn TEXT,unit_id INTEGER,line INTEGER,col INTEGER);
INSERT INTO units VALUES(1,'x.atto','accepted'); INSERT INTO functions VALUES('f',1,NULL); INSERT INTO site_keys VALUES('s','f',1,1,1);
INSERT INTO runtime.cov_runs VALUES('other','B','t',1,0,'0'); INSERT INTO runtime.cov_hits VALUES('other','B',0,1);
''')
n=0
for dup,complete,lost,sat,pass_present,target_hit,pass_hit,match,kind,owner in itertools.product((0,1),repeat=10):
 db.executescript("DELETE FROM runtime.cov_runs WHERE map_id='A';DELETE FROM runtime.cov_hits WHERE map_id='A';DELETE FROM runtime.cov_sites;UPDATE functions SET rejected=NULL;")
 db.execute('UPDATE functions SET rejected=?',(None if owner else 'bad',))
 db.execute("INSERT INTO runtime.cov_sites VALUES('A',0,'s',?,1,1,?)",('x.atto' if match else 'y.atto','region' if kind else 'branch'))
 db.execute("INSERT INTO runtime.cov_runs VALUES('f','A','t',?,0,?)",(complete,str(lost)))
 if pass_present: db.execute("INSERT INTO runtime.cov_runs VALUES('p','A',?,1,1,'0')",('t' if dup else 'p',))
 if target_hit: db.execute("INSERT INTO runtime.cov_hits VALUES('f','A',0,1)")
 if sat: db.execute("INSERT INTO runtime.cov_hits VALUES('f','A',1,4294967295)")
 if pass_present and pass_hit: db.execute("INSERT INTO runtime.cov_hits VALUES('p','A',0,1)")
 eligible=bool(complete and not lost and not sat and not(dup and pass_present)); p=bool(pass_present and not dup)
 valid=eligible and p and target_hit and match and kind and owner
 expected=[(int(eligible),int(p),int(eligible),0,'s','x.atto',1,1,1,pass_hit)] if valid else [(int(eligible),int(p),int(eligible),None,None,None,None,None,None,None)]
 got=db.execute(sql,('A','f')).fetchall()
 if got!=expected: raise AssertionError((got,expected))
 n+=1
print('PASS',n,'cases')
