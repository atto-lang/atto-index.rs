"""Exhaustive finite SQL owner matching model; not native Rust execution."""
import hashlib
import itertools
import pathlib
import sqlite3

sql = (pathlib.Path(__file__).resolve().parents[1] / 'src/pr_priority_candidates.sql').read_text()
db = sqlite3.connect(':memory:')
db.executescript('CREATE TABLE units(id INTEGER PRIMARY KEY,path TEXT); INSERT INTO units VALUES(1,"a.atto"),(2,"b.atto");')
tables = ['functions','bindings','guards','site_keys']
kinds = ['function','binding','guard','site']
for table in tables:
    db.execute(f'CREATE TABLE {table}(key TEXT,unit_id INT,line INT,col INT,fn TEXT)')
checks = cases = position_mutant = kind_mutant = ambiguity_mutant = owner_mutant = 0
variants = [None, (1,1,1,'a::f'), (1,1,1,'a::g'), (2,1,1,'a::f'), (1,2,1,'a::f'), (1,1,2,'a::f')]
for rows in itertools.product(variants, repeat=4):
    for table, row in zip(tables, rows):
        db.execute(f'DELETE FROM {table}')
        if row is not None:
            db.execute(f'INSERT INTO {table} VALUES (?,?,?,?,?)', ('key',*row))
    actual = db.execute(sql, ('key','a.atto',1,1)).fetchall()
    oracle = [(kind,'key' if kind=='function' else row[3]) for kind,row in zip(kinds,rows) if row is not None and row[:3]==(1,1,1)]
    assert sorted(actual)==sorted(oracle[:2]); checks+=1
    for kind, owners in itertools.product(['function','region','branch'],[set(),{'key'},{'a::f'},{'a::g'},{'key','a::f','a::g'}]):
        cases+=1
        def admitted(candidates):
            return len(candidates)==1 and ((kind,candidates[0][0]) in [('function','function'),('region','site')]) and candidates[0][1] in owners
        expected = len(oracle)==1 and ((kind,oracle[0][0]) in [('function','function'),('region','site')]) and oracle[0][1] in owners
        assert admitted(actual)==expected; checks+=1
        any_position=[(k,'key' if k=='function' else row[3]) for k,row in zip(kinds,rows) if row is not None and row[0]==1]
        position_mutant+=admitted(any_position)!=expected
        kind_mutant+=(len(oracle)==1 and oracle[0][1] in owners)!=expected
        ambiguity_mutant+=(any((kind,k) in [('function','function'),('region','site')] and owner in owners for k,owner in oracle))!=expected
        owner_mutant+=(len(oracle)==1 and (kind,oracle[0][0]) in [('function','function'),('region','site')])!=expected
assert min(position_mutant,kind_mutant,ambiguity_mutant,owner_mutant)>0
print(dict(configurations=cases,assertions=checks,position_mutant=position_mutant,kind_mutant=kind_mutant,ambiguity_mutant=ambiguity_mutant,owner_mutant=owner_mutant))
print('sql blob',hashlib.sha1(b'blob '+str(len(sql.encode())).encode()+b'\0'+sql.encode()).hexdigest())
