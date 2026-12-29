; Abstract per-key refinement of two-phase function-owned row replacement.
; Owner 0 denotes absence. Dirty owners are determined by exact projection
; differences (assumed here, not a proof of digest collision resistance).
; Payload is opaque; each key domain must satisfy these assumptions separately.
(set-logic QF_UFLIA)
(declare-sort Payload 0)
(declare-const old Int)
(declare-const new Int)
(declare-const old-payload Payload)
(declare-const new-payload Payload)
(declare-fun dirty (Int) Bool)
(assert (and (>= old 0) (>= new 0)))
(define-fun old-present () Bool (distinct old 0))
(define-fun new-present () Bool (distinct new 0))
(define-fun differs () Bool
  (or (distinct old new) (and old-present new-present (distinct old-payload new-payload))))
; If a key's owner or payload changes, both participating owners must be dirty.
(assert (=> (and differs old-present) (dirty old)))
(assert (=> (and differs new-present) (dirty new)))
(define-fun retained () Bool (and old-present (not (dirty old))))
(define-fun inserted () Bool (and new-present (dirty new)))
(define-fun final-present () Bool (or retained inserted))
(define-fun final-owner () Int (ite inserted new (ite retained old 0)))
(define-fun final-payload () Payload (ite inserted new-payload old-payload))
(check-sat)
; All dirty owners are deleted first: no retained key collides with insertion.
(push)
(assert (and retained inserted))
(check-sat)
(pop)
; Presence exactly matches a clean rebuild.
(push)
(assert (distinct final-present new-present))
(check-sat)
(pop)
; Ownership exactly matches a clean rebuild, including absence.
(push)
(assert (distinct final-owner new))
(check-sat)
(pop)
; Payload exactly matches a clean rebuild for present keys.
(push)
(assert (and new-present (distinct final-payload new-payload)))
(check-sat)
(pop)
; An unchanged owner is not deleted or reinserted, even if others are dirty.
(push)
(assert (and old-present (not (dirty old))))
(assert (or (not retained) inserted (distinct final-owner old) (distinct final-payload old-payload)))
(check-sat)
(pop)
; Mutant: insert before deleting the dirty former owner during a key transfer.
(push)
(assert (and old-present new-present (distinct old new) inserted))
(check-sat)
(pop)
; Mutant: omit insertion of a newly allocated key.
(push)
(assert (and (not old-present) new-present inserted (not retained)))
(check-sat)
(pop)
; Mutant: retain every old key regardless of owner deletion.
(push)
(assert (and old-present (not new-present)))
(check-sat)
(pop)
; Mutant: use owner identity alone to identify unchanged payloads.
(push)
(assert (and old-present (= old new) (distinct old-payload new-payload)))
(check-sat)
(pop)
