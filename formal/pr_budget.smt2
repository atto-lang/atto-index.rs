; Full-width checked-add admission: no claims about implementation refinement.
(set-logic QF_BV)
(declare-const used (_ BitVec 64))
(declare-const next (_ BitVec 64))
(declare-const limit (_ BitVec 64))
(define-fun sum () (_ BitVec 64) (bvadd used next))
(define-fun wide () (_ BitVec 65) (bvadd ((_ zero_extend 1) used) ((_ zero_extend 1) next)))
(define-fun admit () Bool (and (bvuge sum used) (bvule sum limit)))
(define-fun oracle () Bool (bvule wide ((_ zero_extend 1) limit)))
; Exact equivalence, including unsigned overflow.
(push)
(assert (xor admit oracle))
(check-sat)
(pop)
; Repeated admission never decreases the used budget.
(push)
(assert (and admit (bvult sum used)))
(check-sat)
(pop)
; Admitted result never exceeds the bound.
(push)
(assert (and admit (bvugt wide ((_ zero_extend 1) limit))))
(check-sat)
(pop)
; Removing overflow check admits a counterexample.
(push)
(assert (and (bvule sum limit) (not oracle)))
(check-sat)
(pop)
; Removing upper bound admits a counterexample.
(push)
(assert (and (bvuge sum used) (not oracle)))
(check-sat)
(pop)
