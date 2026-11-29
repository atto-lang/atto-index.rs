"""Finite SQL/receipt classification oracle; not native Rust execution."""
import itertools
import pathlib
import sqlite3
import hashlib
sql = (pathlib.Path(__file__).resolve().parents[1] / 'src/contract_evidence.sql').read_bytes()
db = sqlite3.connect(':memory:')
db.execute("ATTACH DATABASE ':memory:' AS runtime")
db.executescript('''CREATE TABLE runtime.cov_sites(map_id TEXT,ordinal INT,semantic_id TEXT);
CREATE TABLE runtime.cov_runs(run_id TEXT,map_id TEXT,test_id TEXT,complete INT,passed INT,lost_events TEXT);
CREATE TABLE runtime.cov_hits(run_id TEXT,map_id TEXT,ordinal INT,count INT);
CREATE TABLE runtime.cov_assertions(run_id TEXT,map_id TEXT,ordinal INT,contract_id TEXT,passed INT);
INSERT INTO runtime.cov_sites VALUES ('m',0,'s'),('m',1,'other'),('foreign',0,'s');''')
def classify(row):
    if row is None:return 'unknown_site'
    _,n,valid,hit,named,bad=row
    if not n:return 'missing_test_receipt'
    if n!=1:return 'duplicate_test_receipts'
    if valid!=1:return 'invalid_execution'
    if bad:return 'contradictory_assertion'
    if not hit:return 'not_observed'
    if not named:return 'observed_without_named_assertion'
    return 'declared_assertion_match'
cases=checks=wrong_contract=retry=foreign=saturation=0
for complete,passed,loss,sat,hit,assertion,mode in itertools.product((0,1),(0,1),(0,1),(0,1),(0,1),('none','named','other','failed'),('single','missing','retry','foreign')):
    for t in ('cov_runs','cov_hits','cov_assertions'):db.execute('DELETE FROM runtime.'+t)
    def insert(rid,mp,tid,done,ok,lost,saturated,observed,claim):
        db.execute('INSERT INTO runtime.cov_runs VALUES (?,?,?,?,?,?)',(rid,mp,tid,done,ok,str(lost)))
        if saturated:db.execute('INSERT INTO runtime.cov_hits VALUES (?,?,1,4294967295)',(rid,mp))
        if observed:db.execute('INSERT INTO runtime.cov_hits VALUES (?,?,0,1)',(rid,mp))
        if claim!='none':db.execute('INSERT INTO runtime.cov_assertions VALUES (?,?,0,?,?)',(rid,mp,'c' if claim in ('named','failed') else 'wrong',int(claim!='failed')))
    if mode in ('single','retry'):insert('r','m','t',complete,passed,loss,sat,hit,assertion)
    if mode=='retry':insert('retry','m','t',1,1,0,0,1,'named')
    insert('foreign','foreign','t',1,1,0,0,1,'named')
    insert('other','m','other',1,1,0,0,1,'named')
    row=db.execute(sql.decode(),('m','s','t','c')).fetchone()
    expected=('missing_test_receipt' if mode in ('missing','foreign') else 'duplicate_test_receipts' if mode=='retry' else 'invalid_execution' if not complete or not passed or loss or sat else 'contradictory_assertion' if assertion=='failed' else 'not_observed' if not hit else 'declared_assertion_match' if assertion=='named' else 'observed_without_named_assertion')
    assert classify(row)==expected;checks+=1
    assert classify(db.execute(sql.decode(),('m','absent','t','c')).fetchone())=='unknown_site';checks+=1
    cases+=1
    wrong_contract+=mode=='single' and expected=='observed_without_named_assertion' and assertion=='other'
    retry+=mode=='retry'
    foreign+=mode in ('missing','foreign')
    saturation+=mode=='single' and complete and passed and not loss and sat and hit and assertion=='named'
assert min(wrong_contract,retry,foreign,saturation)>0
print(dict(cases=cases,checks=checks,wrong_contract=wrong_contract,retry=retry,foreign=foreign,saturation=saturation))
print('sql blob',hashlib.sha1(b'blob '+str(len(sql)).encode()+b'\0'+sql).hexdigest())
