-- Immutable candidate publication; caller holds an immediate transaction.
INSERT INTO error_rank_candidate_v1(epoch,mir_sha256,candidate_sha256,wire)
SELECT e.epoch,?6,?7,?8 FROM error_rank_epoch_v1 e
JOIN error_path_obligation_v1 o USING(unit_id,module_id,declaration_id,boundary)
WHERE e.epoch=?1 AND e.unit_id=?2 AND e.module_id=?3 AND e.declaration_id=?4 AND e.boundary=?5
  AND o.obligation_sha256=?9
ON CONFLICT(epoch) DO NOTHING;
