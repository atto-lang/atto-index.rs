"""Independent SQLite FTS5 scope-isolation model; not Rust execution."""
import itertools
import sqlite3
import tempfile
from pathlib import Path


def require(ok):
    if not ok:
        raise RuntimeError('reference invariant failed')


def expression(query):
    if len(query.encode('utf-8')) > 4096:
        raise ValueError('query budget')
    words = ''.join(c if c.isalnum() else ' ' for c in query).split()
    if not 1 <= len(words) <= 32:
        raise ValueError('term budget')
    return ' OR '.join('"' + word + '"' for word in words)


def search(db, scope, query, exclude=None, k=100):
    expr = expression(query)
    with sqlite3.connect(':memory:') as fts:
        fts.execute("CREATE VIRTUAL TABLE keys USING fts5(kind UNINDEXED, entity_key, tokenize='unicode61')")
        rows = db.execute('SELECT kind, entity_key FROM entries WHERE scope=? ORDER BY kind,entity_key', (scope,))
        fts.executemany('INSERT INTO keys(kind,entity_key) VALUES (?,?)', (row for row in rows if row != exclude))
        return fts.execute('SELECT kind,entity_key FROM keys WHERE keys MATCH ? ORDER BY bm25(keys),kind COLLATE BINARY,entity_key COLLATE BINARY LIMIT ?', (expr,k)).fetchall()


def main():
    cases = 0
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / 'index.sqlite'
        db = sqlite3.connect(path)
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('CREATE TABLE entries(scope TEXT,kind TEXT,entity_key TEXT,PRIMARY KEY(scope,kind,entity_key))')
        items = [('file','actor_heap.atto'),('file','mailbox.atto'),('symbol','actor guard'),('concept','ownership transfer'),('file','日本語.atto')]
        db.executemany('INSERT INTO entries VALUES (?,?,?)', [('A',*row) for row in items])
        db.commit()
        ro = sqlite3.connect(path.as_uri()+'?mode=ro',uri=True)
        queries = ('actor','heap','mailbox','ownership transfer','日本語','"actor" OR mailbox*','NEAR(actor heap)','not-present')
        before = {q:search(ro,'A',q) for q in queries}
        require(before['actor'] and before['日本語'] and not before['not-present'])
        for n in range(1,17):
            db.executemany('INSERT INTO entries VALUES (?,?,?)', [('B','file',f'actor heap {n} {i}') for i in range(n)])
            db.commit()
            for q in queries:
                require(search(ro,'A',q)==before[q])
                cases += 1
        for q,k,exclude in itertools.product(queries,(1,2,5),[None,*items]):
            whole=search(ro,'A',q,exclude)
            require(search(ro,'A',q,exclude,k)==whole[:k])
            require(exclude not in whole)
            cases+=1
        ro.execute('BEGIN')
        pinned=search(ro,'A','actor')
        db.execute('INSERT INTO entries VALUES (?,?,?)',('A','file','actor_new.atto'))
        db.commit()
        require(search(ro,'A','actor')==pinned)
        ro.commit()
        require(('file','actor_new.atto') in search(ro,'A','actor'))
        cases+=2
        try:
            ro.execute('DELETE FROM entries')
        except sqlite3.OperationalError:
            cases+=1
        else:
            raise RuntimeError('read-only write accepted')
        for bad in ('', '---', 'x '*33, 'x'*4097):
            try:
                expression(bad)
            except ValueError:
                cases+=1
            else:
                raise RuntimeError('invalid expression admitted')
        ro.close(); db.close()
    require(cases==279)
    print(f'{cases} checks: FTS5 scope isolation, stable limits, exclusions, read snapshots, read-only access and query budgets')

if __name__ == '__main__':
    main()
