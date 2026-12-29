"""Bounded model of the exact scoped binding SQL; not native Rust execution."""
import itertools
import sqlite3
from pathlib import Path
import hashlib

sql = (Path(__file__).resolve().parents[1] / 'src/contract_content_binding.sql').read_bytes()
db = sqlite3.connect(':memory:')
db.execute("ATTACH ':memory:' AS runtime")
db.executescript('''CREATE TABLE runtime.cov_runs(run_id TEXT PRIMARY KEY,map_id TEXT,test_id TEXT);
CREATE TABLE runtime.cov_run_bindings_v1(run_id TEXT PRIMARY KEY,map_id TEXT,test_sha256 TEXT,inventory_sha256 TEXT,artifact_sha256 TEXT);''')
expected = ('a'*64,'b'*64,'c'*64)
checks = cases = 0
for present,bound,test,inv,artifact,retry,asserted in itertools.product((False,True),repeat=7):
    db.execute('DELETE FROM runtime.cov_runs')
    db.execute('DELETE FROM runtime.cov_run_bindings_v1')
    def add(run,mp,tid,values):
        db.execute('INSERT INTO runtime.cov_runs VALUES (?,?,?)',(run,mp,tid))
        if values is not None:
            db.execute('INSERT INTO runtime.cov_run_bindings_v1 VALUES (?,?,?,?,?)',(run,mp,*values))
    values=tuple(w if ok else 'd'*64 for w,ok in zip(expected,(test,inv,artifact)))
    if present:add('r','m','t',values if bound else None)
    if retry:add('retry','m','t',expected)
    add('foreign','other','t',expected)
    add('other','m','other',expected)
    rows=db.execute(sql.decode(),('m','t')).fetchall()
    status=('missing' if not rows else 'duplicate' if len(rows)!=1 else 'unbound' if None in rows[0][1:] else 'declared_match' if rows[0][1:]==expected else 'identity_mismatch')
    oracle=('duplicate' if present and retry else 'declared_match' if retry else 'missing' if not present else 'unbound' if not bound else 'declared_match' if test and inv and artifact else 'identity_mismatch')
    if status!=oracle or any(r[0] in ('foreign','other') for r in rows):raise AssertionError('scope or classification mismatch')
    checks+=2
    combined=asserted and status=='declared_match'
    if combined!=(asserted and (retry and not present or present and not retry and bound and test and inv and artifact)):raise AssertionError('false combined admission')
    checks+=1;cases+=1
print(dict(cases=cases,checks=checks,sqlite=sqlite3.sqlite_version,sql_blob=hashlib.sha1(b'blob '+str(len(sql)).encode()+b'\0'+sql).hexdigest()))
