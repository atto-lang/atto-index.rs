"""Bounded SQL inventory model; not Rust/API execution or cross-DB atomicity."""
import hashlib
import itertools
import json
from pathlib import Path
import sqlite3
import tempfile

SQL = (Path(__file__).resolve().parents[1] / 'src/contract_evidence.sql').read_text()
SCHEMA = '''CREATE TABLE cov_sites(map_id TEXT,ordinal INT,semantic_id TEXT);
CREATE TABLE cov_runs(run_id TEXT,map_id TEXT,test_id TEXT,complete INT,passed INT,lost_events TEXT);
CREATE TABLE cov_hits(run_id TEXT,map_id TEXT,ordinal INT,count INT);
CREATE TABLE cov_assertions(run_id TEXT,map_id TEXT,ordinal INT,contract_id TEXT,passed INT);
INSERT INTO cov_sites VALUES ('m',0,'s'),('m',1,'other');
'''


def classify(row):
    if row is None: return 'unknown_site'
    _, n, valid, hit, named, bad = row
    if n == 0: return 'missing_test_receipt'
    if n != 1: return 'duplicate_test_receipts'
    if valid != 1: return 'invalid_execution'
    if bad: return 'contradictory_assertion'
    if not hit: return 'not_observed'
    if not named: return 'observed_without_named_assertion'
    return 'declared_assertion_match'


def populate(db):
    for run, test, done, passed in [('ok','match',1,1),('wrong','wrong',1,1),
            ('empty','empty',1,1),('bad','bad',1,1),('incomplete','incomplete',0,1),
            ('retry1','retry',1,1),('retry2','retry',1,1)]:
        db.execute('INSERT INTO cov_runs VALUES (?,?,?,?,?,?)',(run,'m',test,done,passed,'0'))
        if run!='empty':db.execute('INSERT INTO cov_hits VALUES (?,?,0,1)',(run,'m'))
    for run,contract,passed in [('ok','c',1),('wrong','unrelated',1),('bad','c',0)]:
        db.execute('INSERT INTO cov_assertions VALUES (?,?,0,?,?)',(run,'m',contract,passed))
    db.commit()

EXPECTED = {
    ('s','match','c'):'declared_assertion_match',
    ('s','wrong','c'):'observed_without_named_assertion',
    ('s','empty','c'):'not_observed',
    ('s','bad','c'):'contradictory_assertion',
    ('s','incomplete','c'):'invalid_execution',
    ('s','retry','c'):'duplicate_test_receipts',
    ('s','missing','c'):'missing_test_receipt',
    ('absent','match','c'):'unknown_site',
}


def review(db, keys):
    if not 1 <= len(keys) <= 64 or len(keys)!=len(set(keys)):
        raise ValueError('invalid inventory')
    keys=sorted(keys)
    return [(key,classify(db.execute(SQL,('m',*key)).fetchone())) for key in keys]


def require(ok):
    if not ok: raise AssertionError('inventory oracle mismatch')


def main():
    checks=cases=0
    with tempfile.TemporaryDirectory() as temp:
        path=str(Path(temp)/'runtime.sqlite')
        writer=sqlite3.connect(path)
        writer.execute('PRAGMA journal_mode=WAL')
        writer.executescript(SCHEMA)
        populate(writer)
        reader=sqlite3.connect(':memory:')
        reader.execute('ATTACH DATABASE ? AS runtime',(path,))
        keys=list(EXPECTED)
        for n in range(1,len(keys)+1):
            for subset in itertools.combinations(keys,n):
                expected=sorted((k,EXPECTED[k]) for k in subset)
                for order in (subset,tuple(reversed(subset))):
                    actual=review(reader,order)
                    require(actual==expected);checks+=1
                    require(len(actual)==len(subset));checks+=1
                    require(all(s=='declared_assertion_match' for _,s in actual)==(subset==(keys[0],)));checks+=1
                    cases+=1
        for invalid in ([],[keys[0],keys[0]],keys*9):
            try:review(reader,invalid)
            except ValueError:checks+=1
            else:raise AssertionError('invalid inventory accepted')
        # Pin runtime snapshot with first read; a concurrent commit must not
        # change the later obligation evaluation within that same snapshot.
        reader.execute('BEGIN')
        require(review(reader,[keys[0]])==[(keys[0],EXPECTED[keys[0]])]);checks+=1
        writer.execute("INSERT INTO cov_assertions VALUES ('wrong','m',0,'c',1)")
        writer.commit()
        require(review(reader,[keys[1]])==[(keys[1],EXPECTED[keys[1]])]);checks+=1
        reader.commit()
        require(review(reader,[keys[1]])==[(keys[1],'declared_assertion_match')]);checks+=1
        reader.close();writer.close()
    raw=SQL.encode()
    print(dict(cases=cases,checks=checks,sql_blob=hashlib.sha1(b'blob '+str(len(raw)).encode()+b'\0'+raw).hexdigest(),sqlite=sqlite3.sqlite_version))

if __name__=='__main__':main()
