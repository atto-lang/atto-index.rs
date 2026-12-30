WITH RECURSIVE affected(id) AS (
    SELECT receipt_id FROM proof_receipt_inputs_v1 WHERE name=?1
    UNION
    SELECT i.receipt_id FROM affected a
    JOIN proof_receipts_v1 r ON r.id=a.id
    JOIN proof_receipt_inputs_v1 i
      ON i.name='receipt:' || r.claim AND i.digest=a.id
    LIMIT 1025
)
SELECT id FROM affected ORDER BY id;
