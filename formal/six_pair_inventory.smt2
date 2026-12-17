; Six-producer pair inventory: 15 distinct pair identities.
; Abstract mask/count proof, not compiler or Python implementation refinement.
(set-logic QF_BV)
(declare-const seen (_ BitVec 15))
(declare-const pair (_ BitVec 4))
(define-fun bit () (_ BitVec 15) (bvshl (_ bv1 15) ((_ zero_extend 11) pair)))
(define-fun valid () Bool (bvult pair #xf))
(define-fun fresh () Bool (= (bvand seen bit) (_ bv0 15)))
(define-fun admitted () Bool (and valid fresh))
(define-fun next () (_ BitVec 15) (ite admitted (bvor seen bit) seen))
(define-fun count ((x (_ BitVec 15))) (_ BitVec 4)
  (bvadd
    ((_ zero_extend 3) ((_ extract 0 0) x))
    ((_ zero_extend 3) ((_ extract 1 1) x))
    ((_ zero_extend 3) ((_ extract 2 2) x))
    ((_ zero_extend 3) ((_ extract 3 3) x))
    ((_ zero_extend 3) ((_ extract 4 4) x))
    ((_ zero_extend 3) ((_ extract 5 5) x))
    ((_ zero_extend 3) ((_ extract 6 6) x))
    ((_ zero_extend 3) ((_ extract 7 7) x))
    ((_ zero_extend 3) ((_ extract 8 8) x))
    ((_ zero_extend 3) ((_ extract 9 9) x))
    ((_ zero_extend 3) ((_ extract 10 10) x))
    ((_ zero_extend 3) ((_ extract 11 11) x))
    ((_ zero_extend 3) ((_ extract 12 12) x))
    ((_ zero_extend 3) ((_ extract 13 13) x))
    ((_ zero_extend 3) ((_ extract 14 14) x))))
; Fresh valid receipts add exactly one pair.
(push) (assert admitted) (assert (distinct (count next) (bvadd (count seen) #x1))) (check-sat) (pop)
; Rejected receipts leave the inventory unchanged.
(push) (assert (not admitted)) (assert (distinct next seen)) (check-sat) (pop)
; Accepted pairs are never removed.
(push) (assert (distinct (bvand next seen) seen)) (check-sat) (pop)
; Full count iff all distinct pairs were admitted.
(push) (assert (xor (= (count seen) #xf) (= seen (_ bv32767 15)))) (check-sat) (pop)
; Removing freshness admits duplicate counting.
(push) (assert valid) (assert (not fresh)) (assert (distinct (count (bvor seen bit)) (bvadd (count seen) #x1))) (check-sat) (pop)
; Removing range admission accepts an out-of-range non-pair.
(push) (assert (not valid)) (assert fresh) (assert (= (count (bvor seen bit)) (count seen))) (check-sat) (pop)
