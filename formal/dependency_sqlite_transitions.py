"""Actual SQLite transition/reference checks, not Rust implementation execution."""
import sqlite3,itertools,hashlib,pathlib
schema=(pathlib.Path(__file__).resolve().parents[1]/"schema"/"dependency_manifest_v1.sql").read_text()
ids="abc"; pairs=list(itertools.product(ids,repeat=2)); dims=("interface","implementation","analysis")
def new_db():
    db=sqlite3.connect(":memory:")
    db.execute("pragma foreign_keys=on")
    db.executescript(schema)
    return db
def make(edges,live,mask):
    entries={x:tuple(hashlib.sha256(f'{x}:{d}:{int(bool(mask&(1<<ids.index(x))) and d=="interface")}'.encode()).hexdigest() for d in dims) for x in live}
    deps={(a,b,d,entries[b][dims.index(d)]) for a,b,d in edges if a in live and b in live}
    return entries,deps
def normalized(db):
    return (dict((x[0],x[1:]) for x in db.execute("select * from dep_declaration_v1")),set(db.execute("select * from dep_consumed_v1")))
def write(db,old,new):
    oe,od=old; ne,nd=new
    changed={k for k in oe.keys()|ne.keys() if oe.get(k)!=ne.get(k) or {x for x in od if x[0]==k}!={x for x in nd if x[0]==k}}
    db.execute("begin immediate")
    for x in changed:db.execute("delete from dep_consumed_v1 where owner=?",(x,))
    for x in changed:
        if x in ne:db.execute("insert into dep_declaration_v1 values(?,?,?,?) on conflict(id) do update set interface_sha256=excluded.interface_sha256,implementation_sha256=excluded.implementation_sha256,analysis_sha256=excluded.analysis_sha256",(x,*ne[x]))
        else:db.execute("delete from dep_declaration_v1 where id=?",(x,))
    for row in nd:
        if row[0] in changed:db.execute("insert into dep_consumed_v1 values(?,?,?,?)",row)
    db.commit();return changed
count=retained=0
for graph in range(512):
    edges=[(a,b,dims[i%3]) for i,(a,b) in enumerate(pairs) if graph&(1<<i)]
    old=make(edges,ids,0)
    for mask in range(8):
        for delete in (False,True):
            live="".join(x for i,x in enumerate(ids) if not(delete and mask&(1<<i)))
            new=make(edges,live,0 if delete else mask)
            db=new_db();write(db,({},set()),old)
            prior=dict(db.execute("select id,rowid from dep_declaration_v1"))
            changed=write(db,old,new)
            assert normalized(db)==new
            assert not list(db.execute("pragma foreign_key_check"))
            after=dict(db.execute("select id,rowid from dep_declaration_v1"))
            for x in set(prior)&set(after)-changed:
                assert prior[x]==after[x];retained+=1
            clean=new_db();write(clean,({},set()),new)
            assert normalized(db)==normalized(clean)
            db.close();clean.close();count+=1
assert (count,retained)==(8192,8576)
print(f"{count}/{count} SQLite transitions equal clean rebuild; {retained} unchanged row identities retained")
db=new_db();old=make([("a","b","interface"),("b","a","analysis")],ids,0);write(db,({},set()),old)
db.execute("begin immediate");db.execute("delete from dep_declaration_v1 where id=?",("b",))
try:db.commit();raise AssertionError("dangling target admitted")
except sqlite3.IntegrityError:db.rollback()
assert normalized(db)==old
print("Deferred dangling target rolled back cyclic manifest")
db.execute("begin immediate");db.execute("insert into dep_snapshot_v1 values(1,1,?,?)",("a"*64,"c"*64));db.commit()
for vals in [(2,1,"b"*64,"d"*64),(1,-1,"b"*64,"d"*64)]:
    try:db.execute("insert or replace into dep_snapshot_v1 values(?,?,?,?)",vals);raise AssertionError("bad snapshot admitted")
    except sqlite3.IntegrityError:db.rollback()
assert db.execute("select * from dep_snapshot_v1").fetchall()==[(1,1,"a"*64,"c"*64)]
print("2/2 invalid snapshot rows rejected")
