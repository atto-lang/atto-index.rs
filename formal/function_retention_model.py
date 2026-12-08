"""SQLite reference for function-owned multiset row retention, not Rust execution."""
import sqlite3, itertools, hashlib, json

DDL = '''CREATE TABLE units(id INTEGER PRIMARY KEY, generation INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS function_fact_receipts_v1 (
  unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  fact_sha256 TEXT NOT NULL,
  PRIMARY KEY(unit_id,key)
);
CREATE TABLE facts(unit_id INTEGER NOT NULL REFERENCES units(id) ON DELETE CASCADE, fn TEXT NOT NULL, kind TEXT NOT NULL, line INTEGER NOT NULL, value TEXT NOT NULL);
'''
NAMES = ('a','b','c')

def check(ok, message):
    if not ok:
        raise AssertionError(message)

def make(states):
    rows = {}
    for name, state in zip(NAMES, states):
        if state:
            f = [('function',1,name),('ref',2,'x')]
            if state==2: f.append(('ref',2,'x'))
            if state==3: f[1]=('ref',3,'x')
            rows[name]=f
    return rows

def receipt(name, rows):
    return hashlib.sha256(json.dumps(['atto-function-facts-v1',name,sorted(rows)],separators=(',',':')).encode()).hexdigest()
def open_db():
    d=sqlite3.connect(':memory:');d.execute('pragma foreign_keys=on');d.executescript(DDL);d.execute('insert into units values(1,1)');d.commit();return d

def apply(d,new,fail=False):
    old=dict(d.execute('select key,fact_sha256 from function_fact_receipts_v1'))
    expected={k:receipt(k,v) for k,v in new.items()}
    changed={k for k in old.keys()|expected.keys() if old.get(k)!=expected.get(k)}
    d.execute('begin immediate')
    try:
        for k in changed:
            d.execute('delete from facts where unit_id=1 and fn=?',(k,));d.execute('delete from function_fact_receipts_v1 where unit_id=1 and key=?',(k,))
        for k in sorted(changed & expected.keys()):
            d.executemany('insert into facts values(1,?,?,?,?)',[(k,*r) for r in new[k]])
            d.execute('insert into function_fact_receipts_v1 values(1,?,?)',(k,expected[k]))
        if fail: raise ValueError('injected failure')
        d.commit()
    except ValueError:
        d.rollback()
        return None
    return changed

def snapshot(d):
    return (list(d.execute('select * from facts order by fn,kind,line,value')),list(d.execute('select * from function_fact_receipts_v1 order by key')))
def row_ids(d):
    out={}
    for row in d.execute('select fn,rowid from facts order by rowid'):
        out.setdefault(row[0],[]).append(row[1])
    return out

count=retained=0
states=list(itertools.product(range(4),repeat=3))
for a,b in itertools.product(states,repeat=2):
    old,new=make(a),make(b);d=open_db();apply(d,old);prior=row_ids(d);old_snapshot=snapshot(d)
    unchanged={k for k in old.keys()&new.keys() if sorted(old[k])==sorted(new[k])}
    d.execute('create temp table protected(fn text primary key)');d.executemany('insert into protected values(?)',[(x,) for x in unchanged]);d.executescript("create temp trigger forbid_delete before delete on facts when old.fn in (select fn from protected) begin select raise(abort,'unchanged fact rewritten'); end; create temp trigger forbid_update before update on facts when old.fn in (select fn from protected) begin select raise(abort,'unchanged fact rewritten'); end;")
    check(apply(d,new,True) is None, 'injected failure must be reported')
    check(snapshot(d)==old_snapshot and row_ids(d)==prior, 'rollback changed snapshot')
    changed=apply(d,new);check(changed==(old.keys()|new.keys())-unchanged, 'wrong changed owners')
    clean=open_db();apply(clean,new);check(snapshot(d)==snapshot(clean), 'incremental differs from clean')
    after=row_ids(d)
    for k in unchanged:
        check(prior[k]==after[k], 'retained row identity changed');retained+=len(prior[k])
    check(not list(d.execute('pragma foreign_key_check')), 'foreign key violation');d.close();clean.close();count+=1
check(count==4096 and retained>0, 'incomplete finite enumeration')
# Negative controls on the multiset receipt: multiplicity and position changes
# must remain distinguishable, while order-only changes must not.
base=[('function',1,'a'),('ref',2,'x')]
check(receipt('a',base)==receipt('a',list(reversed(base))), 'row ordering affected digest')
check(receipt('a',base)!=receipt('a',base+[base[1]]), 'multiplicity erased')
check(receipt('a',base)!=receipt('a',[base[0],('ref',3,'x')]), 'position erased')
print(f'{count}/{count} incremental/clean equivalence cases; {count} rollback injections; {retained} unchanged fact rows retained; 3 digest controls')
