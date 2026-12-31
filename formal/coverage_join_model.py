"""Exhaustive finite tests of the actual production SQLite join, not compiler qualification."""
import itertools
import sqlite3
from pathlib import Path
sql=(Path(__file__).resolve().parents[1]/'src'/'coverage_site_candidates.sql').read_text()
db=sqlite3.connect(':memory:')
db.executescript('''CREATE TABLE units(id INTEGER PRIMARY KEY,path TEXT,outcome TEXT NOT NULL); CREATE TABLE functions(unit_id INTEGER,key TEXT,qname TEXT,line INTEGER,col INTEGER,rejected TEXT); CREATE TABLE site_keys(unit_id INTEGER,key TEXT,fn TEXT,line INTEGER,col INTEGER); INSERT INTO units VALUES(1,'src/a.atto','accepted'),(2,'src/b.atto','accepted'); INSERT INTO functions VALUES(1,'src/a.atto::f/1','f',1,1,NULL),(2,'src/b.atto::f/1','f',1,1,NULL),(1,'src/a.atto::bad/0','bad',1,1,'rejected'); INSERT INTO site_keys VALUES(1,'src/a.atto::f/1/site/0','src/a.atto::f/1',2,3),(1,'src/a.atto::f/1/site/1','src/a.atto::f/1',2,3),(2,'src/b.atto::f/1/site/0','src/b.atto::f/1',2,3),(1,'src/a.atto::bad/0/site/0','src/a.atto::bad/0',2,3),(1,'src/a.atto::orphan/0/site/0','src/a.atto::orphan/0',2,3),(1,'src/a.atto::wrong/0/site/0','src/b.atto::f/1',2,3);''')
keys={'src/a.atto::f/1':('function','src/a.atto',1,1),'src/b.atto::f/1':('function','src/b.atto',1,1),'src/a.atto::f/1/site/0':('site','src/a.atto',2,3),'src/a.atto::f/1/site/1':('site','src/a.atto',2,3),'src/b.atto::f/1/site/0':('site','src/b.atto',2,3)}
all_keys=list(keys)+['src/a.atto::bad/0','src/a.atto::bad/0/site/0','src/a.atto::orphan/0/site/0','src/a.atto::wrong/0/site/0','src/a.atto::f/1/coverage/0','src/a.atto::f/1/g0','unknown']
rows=[]
for k,u,l,c,t in itertools.product(all_keys,['src/a.atto','src/b.atto','unknown'],[0,1,2,3],[0,1,3,4],['function','region','error','branch','cleanup','ownership','condition','actor','resource','cancellation']):
    fact=keys.get(k); expected=[]
    if fact and fact[1:]==(u,l,c) and ((fact[0]=='function' and t=='function') or (fact[0]=='site' and t in ('region','error'))): expected=[(fact[0],k,u)]
    args=(k,u,l,c,t); assert db.execute(sql,args).fetchall()==expected,(args,expected)
    rows.append((args,expected))
mutants={'function kind':sql.replace(" AND ?5='function'",''),'site kind':sql.replace(" AND ?5 IN ('region','error')",''),'unit':sql.replace(' AND u.path=?2',''),'line':sql.replace(' AND f.line=?3','').replace(' AND s.line=?3',''),'column':sql.replace(' AND f.col=?4','').replace(' AND s.col=?4',''),'rejected':sql.replace(' AND f.rejected IS NULL',''),'owner unit':sql.replace(' AND f.unit_id=s.unit_id','')}
print('SQLite cases',len(rows))
for name,q in mutants.items():
    n=sum(db.execute(q,args).fetchall()!=want for args,want in rows); assert n>0,name; print(name,n)

db.execute("UPDATE units SET outcome='rejected' WHERE id=1")
for key,line,col,kind in [('src/a.atto::f/1',1,1,'function'),('src/a.atto::f/1/site/0',2,3,'region')]:
    if db.execute(sql,(key,'src/a.atto',line,col,kind)).fetchall():
        raise AssertionError('rejected unit correlated')
