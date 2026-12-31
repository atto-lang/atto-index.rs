"""Exercise the real sidecar SQL on separate SQLite connections, not a Rust model.
Run: python3 tests/escape_sqlite_lifecycle.py
"""
import pathlib
import sqlite3
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCHEMA = ROOT / 'schema'
MUTATIONS = [
    "INSERT INTO units(id,path) VALUES(2,'b.atto')",
    "UPDATE units SET sha256='new' WHERE id=1",
    "DELETE FROM units WHERE id=1",
    "INSERT INTO unit_fact_receipts VALUES(2,'facts')",
    "UPDATE unit_fact_receipts SET fact_sha256='new' WHERE unit_id=1",
    "DELETE FROM unit_fact_receipts WHERE unit_id=1",
    "UPDATE meta SET value='2' WHERE key='generation'",
    "UPDATE meta SET value='new' WHERE key='refresh_identity_v1'",
    "INSERT INTO dep_snapshot_v1 VALUES(1,1,'cfg','facts')",  # prepared without row
    "UPDATE dep_snapshot_v1 SET config_sha256='new'",
    "DELETE FROM dep_snapshot_v1",
    "INSERT INTO dep_declaration_v1 VALUES('c','i','b','a')",
    "UPDATE dep_declaration_v1 SET analysis_sha256='new' WHERE id='a'",
    "DELETE FROM dep_declaration_v1 WHERE id='a'",  # cascades consumed edge
    "INSERT INTO dep_consumed_v1 VALUES('b','a','analysis','a')",
    "UPDATE dep_consumed_v1 SET consumed_sha256='new'",
    "DELETE FROM dep_consumed_v1",
    "INSERT INTO meta VALUES('refresh_identity_v1','cfg')",
    "DELETE FROM meta WHERE key='refresh_identity_v1'",
    "INSERT OR REPLACE INTO meta VALUES('generation','2')",
    "DELETE FROM meta WHERE key='generation'",
    "UPDATE meta SET key='old_generation' WHERE key='generation'",
    "UPDATE meta SET key='generation' WHERE key='other'",
    "UPDATE meta SET key='old_refresh' WHERE key='refresh_identity_v1'",
    "UPDATE meta SET key='refresh_identity_v1' WHERE key='other'",
]


def connect(path):
    db = sqlite3.connect(path, isolation_level=None, timeout=0)
    db.executescript('PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; '
                     'PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;')
    return db


def seed(db, mutation=''):
    db.executescript('CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);')
    # Minimal columns monitored by the production source and receipt triggers.
    db.executescript("""
        CREATE TABLE units(id INTEGER PRIMARY KEY, path TEXT, sha256 TEXT, compiler TEXT,
            compiler_version TEXT, compiler_git_sha TEXT, schema TEXT, outcome TEXT,
            source TEXT, generation INTEGER);
        CREATE TABLE unit_fact_receipts(unit_id INTEGER PRIMARY KEY
            REFERENCES units(id) ON DELETE CASCADE, fact_sha256 TEXT NOT NULL);
        INSERT INTO units(id,path,sha256) VALUES(1,'a.atto','initial');
        INSERT INTO unit_fact_receipts VALUES(1,'facts');
    """)
    if mutation.startswith("INSERT INTO unit_fact_receipts"):
        db.execute("INSERT INTO units(id,path) VALUES(2,'b.atto')")
    for name in ('dependency_manifest_v1.sql', 'escape_sidecar_v1.sql'):
        db.executescript((SCHEMA / name).read_text())
    db.executescript("INSERT INTO meta VALUES('generation','1'),"
                     "('refresh_identity_v1','cfg'),('other','unchanged');"
                     "INSERT INTO dep_snapshot_v1 VALUES(1,1,'cfg','facts');"
                     "INSERT INTO dep_declaration_v1 VALUES('a','i','b','a'),('b','i','b','a');"
                     "INSERT INTO dep_consumed_v1 VALUES('a','b','interface','i');")
    if mutation.startswith('INSERT INTO dep_snapshot'):
        db.execute('DELETE FROM dep_snapshot_v1')
    if mutation.startswith("INSERT INTO meta VALUES('refresh") or "key='refresh_identity_v1' WHERE key='other'" in mutation:
        db.execute("DELETE FROM meta WHERE key='refresh_identity_v1'")
    if "key='generation' WHERE key='other'" in mutation:
        db.execute("DELETE FROM meta WHERE key='generation'")
    db.execute("INSERT INTO escape_sidecar_v1 VALUES('a',1,'payload'),('b',1,'payload2')")


def rows(db):
    return db.execute('SELECT * FROM escape_sidecar_v1 ORDER BY owner').fetchall()


class Lifecycle(unittest.TestCase):
    def test_every_mutation_commit_and_rollback(self):
        for mutation in MUTATIONS:
            for commit in (False, True):
                with self.subTest(mutation=mutation, commit=commit), tempfile.TemporaryDirectory() as tmp:
                    path = pathlib.Path(tmp) / 'db'
                    db = connect(path)
                    try:
                        seed(db, mutation)
                        before = rows(db)
                        db.execute('BEGIN')
                        db.execute(mutation)
                        self.assertEqual(rows(db), [])
                        db.execute('COMMIT' if commit else 'ROLLBACK')
                        self.assertEqual(rows(db), [] if commit else before)
                        self.assertEqual(db.execute("SELECT value FROM meta WHERE key='other'").fetchone(),
                                         None if commit and "WHERE key='other'" in mutation else ('unchanged',))
                    finally:
                        db.close()

    def test_wal_read_snapshot_and_stale_writer(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = pathlib.Path(tmp) / 'db'
            reader, writer = connect(path), connect(path)
            try:
                seed(writer)
                reader.execute('BEGIN')
                before = rows(reader)
                self.assertEqual(len(before), 2)
                self.assertEqual(reader.execute("SELECT value FROM meta WHERE key='generation'").fetchone(), ('1',))
                writer.execute('BEGIN IMMEDIATE')
                writer.execute("UPDATE meta SET value='2' WHERE key='generation'")
                self.assertEqual(rows(reader), before)
                writer.execute('COMMIT')
                self.assertEqual(rows(writer), [])
                self.assertEqual(rows(reader), before)
                self.assertEqual(reader.execute("SELECT value FROM meta WHERE key='generation'").fetchone(), ('1',))
                with self.assertRaises(sqlite3.OperationalError) as raised:
                    reader.execute("INSERT INTO escape_sidecar_v1 VALUES('a',1,'stale')")
                self.assertEqual(raised.exception.sqlite_errorcode, sqlite3.SQLITE_BUSY_SNAPSHOT)
                reader.execute('ROLLBACK')
                self.assertEqual(rows(reader), [])
                self.assertEqual(reader.execute("SELECT value FROM meta WHERE key='generation'").fetchone(), ('2',))
            finally:
                reader.close()
                writer.close()

    def test_unrelated_metadata_noop_and_failed_transaction(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = connect(pathlib.Path(tmp) / 'db')
            try:
                seed(db)
                before = rows(db)
                db.execute("UPDATE meta SET value='other' WHERE key='other'")
                db.execute("UPDATE meta SET value=value WHERE key='generation'")
                self.assertEqual(rows(db), before)
                db.execute('BEGIN')
                db.execute("UPDATE meta SET value='2' WHERE key='generation'")
                # Deferred foreign key violation prevents commit.
                db.execute("INSERT INTO dep_consumed_v1 VALUES('a','missing','analysis','a')")
                with self.assertRaises(sqlite3.IntegrityError):
                    db.execute('COMMIT')
                db.execute('ROLLBACK')
                self.assertEqual(rows(db), before)
                self.assertEqual(db.execute("SELECT value FROM meta WHERE key='generation'").fetchone(), ('1',))
            finally:
                db.close()


if __name__ == '__main__':
    unittest.main()
