-- Run only against a disposable database after 0001_sync_v0.sql.
-- This is a schema constraint smoke test, not a sync or concurrency test.
BEGIN;
INSERT INTO atto_index_sync_v0.protocol VALUES
    (true, 0, '00000000-0000-0000-0000-000000000001');
INSERT INTO atto_index_sync_v0.repositories(repo_id) VALUES
    ('00000000-0000-0000-0000-000000000002'),
    ('00000000-0000-0000-0000-000000000003');
DO $$
DECLARE
    a uuid := '00000000-0000-0000-0000-000000000002';
    b uuid := '00000000-0000-0000-0000-000000000003';
    body bytea := convert_to('fixture payload', 'UTF8');
    h bytea := sha256(body);
    other bytea := sha256(convert_to('other payload', 'UTF8'));
    k bytea := sha256(convert_to('fixture input', 'UTF8'));
    m bytea := convert_to('fixture manifest', 'UTF8');
    s bytea := sha256(m);
BEGIN
    INSERT INTO atto_index_sync_v0.bundles VALUES (a,h,body);
    BEGIN
        INSERT INTO atto_index_sync_v0.bundles VALUES (a,other,body);
        RAISE EXCEPTION 'accepted incorrect payload hash';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO atto_index_sync_v0.inputs VALUES (b,k,h);
        RAISE EXCEPTION 'accepted foreign repository bundle reference';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    INSERT INTO atto_index_sync_v0.inputs VALUES (a,k,h);
    INSERT INTO atto_index_sync_v0.snapshots VALUES (a,s,m);
    INSERT INTO atto_index_sync_v0.snapshot_units VALUES (a,s,'src/a.atto',k,h);
    BEGIN
        INSERT INTO atto_index_sync_v0.snapshot_units VALUES (a,s,'src/b.atto',k,other);
        RAISE EXCEPTION 'accepted inconsistent input mapping';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    INSERT INTO atto_index_sync_v0.publications VALUES
        (a,1,'00000000-0000-0000-0000-000000000004',k,s,'refs/heads/main');
    INSERT INTO atto_index_sync_v0.refs VALUES (a,'refs/heads/main',1,s);
    BEGIN
        INSERT INTO atto_index_sync_v0.refs VALUES (a,'refs/heads/other',1,s);
        RAISE EXCEPTION 'accepted reference with mismatched publication';
    EXCEPTION WHEN foreign_key_violation THEN NULL;
    END;
    BEGIN
        INSERT INTO atto_index_sync_v0.publications VALUES
            (a,2,'00000000-0000-0000-0000-000000000004',k,s,'refs/heads/main');
        RAISE EXCEPTION 'accepted duplicate operation identity';
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
END $$;
ROLLBACK;
