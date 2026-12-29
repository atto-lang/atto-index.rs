; Abstract five-producer pair inventory: 10 distinct pair identities.
; This proves the mask/count contract, not Python implementation refinement.
(set-logic QF_BV)
(declare-const seen (_ BitVec 10))
(declare-const pair (_ BitVec 4))
(define-fun bit () (_ BitVec 10) (bvshl #b0000000001 ((_ zero_extend 6) pair)))
(define-fun valid () Bool (bvult pair #xa))
(define-fun fresh () Bool (= (bvand seen bit) #b0000000000))
(define-fun admitted () Bool (and valid fresh))
(define-fun next () (_ BitVec 10) (ite admitted (bvor seen bit) seen))
(define-fun count ((x (_ BitVec 10))) (_ BitVec 4)
  (bvadd ((_ zero_extend 3) ((_ extract 0 0) x))
    ((_ zero_extend 3) ((_ extract 1 1) x))
    ((_ zero_extend 3) ((_ extract 2 2) x))
    ((_ zero_extend 3) ((_ extract 3 3) x))
    ((_ zero_extend 3) ((_ extract 4 4) x))
    ((_ zero_extend 3) ((_ extract 5 5) x))
    ((_ zero_extend 3) ((_ extract 6 6) x))
    ((_ zero_extend 3) ((_ extract 7 7) x))
    ((_ zero_extend 3) ((_ extract 8 8) x))
    ((_ zero_extend 3) ((_ extract 9 9) x))))
; A fresh valid receipt adds exactly one unique pair.
(push) (assert admitted) (assert (distinct (count next) (bvadd (count seen) #x1))) (check-sat) (pop)
; Rejection leaves inventory unchanged.
(push) (assert (not admitted)) (assert (distinct next seen)) (check-sat) (pop)
; No previously admitted pair disappears.
(push) (assert (distinct (bvand next seen) seen)) (check-sat) (pop)
; Exactly ten unique pairs iff the entire inventory is present.
(push) (assert (xor (= (count seen) #xa) (= seen #b1111111111))) (check-sat) (pop)
; Negative control: dropping freshness permits duplicate accounting.
(push) (assert valid) (assert (not fresh))
(assert (distinct (count (bvor seen bit)) (bvadd (count seen) #x1))) (check-sat) (pop)
; Negative control: dropping range admits a non-pair with zero contribution.
(push) (assert (not valid)) (assert fresh) (assert (= (count (bvor seen bit)) (count seen))) (check-sat) (pop)
