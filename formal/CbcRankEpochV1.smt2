; Abstract committed epoch model. Assumes one trusted monotone allocator,
; durable database identity, and publication only after transaction commit.
; No SQL engine refinement, digest authentication or compiler proof claim.
(set-logic QF_LIA)
(declare-const old Int)
(declare-const mid Int)
(declare-const new Int)
(declare-const pinned Int)
(declare-const current Int)
(declare-const oldDigest Int)
(declare-const newDigest Int)
(assert (and (> old 0) (= pinned old)))
; A committed replacement allocates a strictly greater token.
(push)
(assert (> new old))
(assert (= pinned new))
(check-sat)
(pop)
; A->B->A may restore digest but never the old token.
(push)
(assert (and (> mid old) (> new mid) (= oldDigest newDigest)))
(assert (= pinned new))
(check-sat)
(pop)
; A digest-only comparison would permit stale publication.
(push)
(assert (and (> mid old) (> new mid) (= oldDigest newDigest)))
(check-sat)
(pop)
; A current publisher can attach to the new committed incarnation.
(push)
(assert (and (> new old) (= current new)))
(check-sat)
(pop)
; A no-op or rollback preserves the current committed token.
(push)
(assert (= new old))
(assert (not (= pinned new)))
(check-sat)
(pop)
