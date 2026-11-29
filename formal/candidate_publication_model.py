"""Real SQLite/filesystem oracle for staged publication, not native Rust execution."""
import itertools
import os
from pathlib import Path
import sqlite3
import shutil
import tempfile


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def verify():
    cases = published = 0
    for accepted, nonempty, complete, sealed, matching, destination, sidecar in itertools.product((False, True), repeat=7):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            final = root / 'candidate.sqlite'
            stage = root / 'stage'
            stage.mkdir(mode=0o700)
            db = stage / 'candidate.sqlite'
            if destination:
                final.write_bytes(b'existing')
            if sidecar:
                Path(str(final)+'-wal').write_bytes(b'stale')
            conn = sqlite3.connect(db)
            conn.execute('PRAGMA journal_mode=WAL')
            conn.execute('CREATE TABLE facts (id TEXT PRIMARY KEY, value TEXT NOT NULL)')
            conn.execute('INSERT INTO facts VALUES (?,?)', ('a', 'candidate'))
            conn.commit()
            if sealed:
                check(conn.execute('PRAGMA journal_mode=DELETE').fetchone()[0]=='delete', 'seal failed')
            check(conn.execute('PRAGMA integrity_check').fetchone()==('ok',), 'integrity')
            conn.close()
            receipt = sqlite3.connect(f'file:{db}?mode=ro', uri=True)
            actual = receipt.execute('SELECT * FROM facts').fetchall()
            receipt.close()
            if accepted and nonempty and complete and sealed and matching and not destination and not sidecar:
                with db.open('rb') as file:
                    os.fsync(file.fileno())
                os.link(db, final)
                published += 1
            shutil.rmtree(stage)
            expected = all((accepted, nonempty, complete, sealed, matching, not destination, not sidecar))
            check(final.exists() == (destination or expected), 'wrong visibility')
            if destination:
                check(final.read_bytes()==b'existing', 'clobber')
            if expected:
                with sqlite3.connect(f'file:{final}?mode=ro', uri=True) as reopened:
                    check(reopened.execute('SELECT * FROM facts').fetchall()==actual, 'receipt changed')
                    check(reopened.execute('PRAGMA integrity_check').fetchone()==('ok',), 'published integrity')
                check(not Path(str(final)+'-wal').exists(), 'dependent WAL')
            if sidecar:
                check(Path(str(final)+'-wal').read_bytes()==b'stale', 'sidecar clobber')
            cases+=1
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp); a=root/'stage'; b=root/'final'
        a.write_bytes(b'new'); b.write_bytes(b'old')
        try:
            os.link(a,b)
        except FileExistsError:
            pass
        else:
            raise RuntimeError('overwrote existing destination')
        check(b.read_bytes()==b'old','old bytes lost')
        b.unlink(); b.symlink_to(root/'absent')
        try:
            os.link(a,b)
        except FileExistsError:
            pass
        else:
            raise RuntimeError('overwrote dangling symlink')
        check(b.is_symlink(),'symlink changed')
    print(f'{cases} SQLite/filesystem publication states; {published} published; 2 no-clobber races passed')

if __name__=='__main__':
    verify()
