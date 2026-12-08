-- Legacy manifests have no exact fact digest. Never bless them retroactively.
DELETE FROM dep_consumed_v1;
DELETE FROM dep_declaration_v1;
DROP TABLE dep_snapshot_v1;
