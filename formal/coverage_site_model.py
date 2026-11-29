"""Bounded relational model of the exact static site correlation query.

Runs the real SQLite query. Not a proof of producer truth or Rust integration.
"""
from itertools import product
from pathlib import Path
import sqlite3

sql = (Path(__file__).resolve().parents[1] / 'src' / 'coverage_site_candidates.sql').read_text()
db = sqlite3.connect(':memory:')
db.execute('CREATE TABLE units(id INTEGER PRIMARY KEY, path TEXT UNIQUE)')
db.executemany('INSERT INTO units VALUES (?,?)', [(1,'a.atto'),(2,'b.atto')])
relations = [('function','functions'),('binding','bindings'),('guard','guards'),('site','site_keys')]
for kind, table in relations:
    db.execute(f'CREATE TABLE {table}(unit_id INTEGER, key TEXT PRIMARY KEY, line INTEGER, col INTEGER)')
    db.execute(f'INSERT INTO {table} VALUES (1,?,?,?)', (kind+'-key',7,3))
    db.execute(f'INSERT INTO {table} VALUES (2,?,?,?)', (kind+'-other',7,3))

def evaluate(query, key, path, line, col):
    return db.execute(query,(key,path,line,col)).fetchall()

checks=0
for kind, _ in relations:
    for key, path, line, col in product([kind+'-key',kind+'-other','missing'], ['a.atto','b.atto','missing.atto'], [7,8], [3,4]):
        expected = (line==7 and col==3 and ((key==kind+'-key' and path=='a.atto') or (key==kind+'-other' and path=='b.atto')))
        rows=evaluate(sql,key,path,line,col)
        assert len(rows)==int(expected), (kind,key,path,line,col,rows)
        if rows: assert rows==[(kind,key,path)]
        checks+=1
# Same coordinates are not a substitute for an identity. Ambiguous exact
# cross-relation keys must return two candidates, not an arbitrary match.
db.execute("INSERT INTO site_keys VALUES (1,'function-key',7,3)")
assert len(evaluate(sql,'function-key','a.atto',7,3))==2
checks+=1
mutations=[('path',' AND u.path=?2','binding-key','b.atto',7,3),('line', ' AND b.line=?3','binding-key','a.atto',8,3),('column',' AND b.col=?4','binding-key','a.atto',7,4),('key','b.key=?1 AND ','missing','a.atto',7,3)]
for name,token,key,path,line,col in mutations:
    assert not evaluate(sql,key,path,line,col)
    mutant=sql.replace(token,'')
    assert mutant != sql and evaluate(mutant,key,path,line,col), name
print(f'{checks} relational cases; {len(mutations)}/{len(mutations)} query mutants detected')
