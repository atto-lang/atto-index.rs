"""Finite reference for the SQL exact-call lower bound; not Rust execution."""
import itertools as it
import sqlite3
DB = sqlite3.connect(':memory:')
DB.executescript('CREATE TABLE functions(key TEXT PRIMARY KEY); CREATE TABLE calls(fn TEXT,callee TEXT,call_kind TEXT,certainty TEXT);')
DB.executemany('INSERT INTO functions VALUES(?)', [('u::a/0',),('u::b/0',),('u::c/0',)])
query = "SELECT DISTINCT c.fn,c.callee FROM calls c JOIN functions f ON f.key=c.callee WHERE c.call_kind='call' AND c.certainty='EXACT'"
keys = ('u::a/0','u::b/0','u::c/0')
rows = list(it.product(keys, (*keys,'unknown'), ('call','send'), ('EXACT','MAY')))
checked = 0
for a,b in it.product(rows, repeat=2):
    DB.execute('DELETE FROM calls')
    DB.executemany('INSERT INTO calls VALUES(?,?,?,?)', (a,b,a))
    expected = {(x[0],x[1]) for x in (a,b) if x[1] in keys and x[2:] == ('call','EXACT')}
    got = set(DB.execute(query))
    if got != expected: raise RuntimeError((a,b,got,expected))
    for mask in range(1 << len(expected)):
        selected = {edge for i,edge in enumerate(sorted(expected)) if mask & (1<<i)}
        if got.issubset(selected) != (selected == expected): raise RuntimeError('omission oracle')
        checked += 1
print(f'exact-call SQL: {len(rows)**2} row pairs; {checked} manifest subsets PASS')
