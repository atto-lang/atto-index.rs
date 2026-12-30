from pathlib import Path
from itertools import product
import sqlite3
sql=Path(__file__).resolve().parent.parent.joinpath('src','run_difference.sql').read_text()
db=sqlite3.connect(':memory:')
db.executescript('''ATTACH ':memory:' AS runtime;
CREATE TABLE runtime.cov_sites(map_id TEXT,ordinal INTEGER,semantic_id TEXT,kind TEXT,file TEXT,line INTEGER,column_no INTEGER,PRIMARY KEY(map_id,ordinal));
CREATE TABLE runtime.cov_hits(run_id TEXT,map_id TEXT,ordinal INTEGER,count INTEGER,PRIMARY KEY(run_id,map_id,ordinal));
INSERT INTO runtime.cov_sites VALUES ('B',0,'s0','region','b.atto',1,1);
INSERT INTO runtime.cov_hits VALUES ('other','B',0,99),('left','B',0,97),('right','B',0,98),('other','A',0,96);''')
for i in range(3):db.execute("INSERT INTO runtime.cov_sites VALUES ('A',?,?,'region','a.atto',?,1)",(i,f's{i}',i+1))
cases=queries=0
values=(None,1,2,4294967294)
for vals in product(values,repeat=6):
    left,right=vals[:3],vals[3:]
    db.execute("DELETE FROM runtime.cov_hits WHERE map_id='A' AND run_id IN ('left','right')")
    for run,counts in [('left',left),('right',right)]:
        for i,n in enumerate(counts):
            if n is not None:db.execute("INSERT INTO runtime.cov_hits VALUES (?,'A',?,?)",(run,i,n))
    for x,y,aa,bb in [('left','right',left,right),('right','left',right,left)]:
        for after in (-1,0,1,2):
            for limit in (1,2,4):
                expected=[(i,f's{i}','region','a.atto',i+1,1,aa[i],bb[i]) for i in range(3) if i>after and aa[i]!=bb[i]][:limit]
                got=db.execute(sql,('A',x,y,after,limit)).fetchall()
                if got!=expected:raise AssertionError((vals,x,after,limit,got,expected))
                queries+=1
    cases+=1
print(f'PASS inventories={cases} SQL_queries={queries}')
