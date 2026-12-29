; Three-node graph domain: reachability includes paths of length zero.
(set-logic QF_BV)
(declare-const g (_ BitVec 9))
(declare-const a (_ BitVec 2))
(declare-const b (_ BitVec 2))
(declare-const c (_ BitVec 2))
(assert (and (bvult a #b11) (bvult b #b11) (bvult c #b11)))
(define-fun offset ((x (_ BitVec 2)) (y (_ BitVec 2))) (_ BitVec 9)
 (bvadd (bvmul ((_ zero_extend 7) x) #b000000011) ((_ zero_extend 7) y)))
(define-fun edge ((m (_ BitVec 9)) (x (_ BitVec 2)) (y (_ BitVec 2))) Bool
 (not (= (bvand m (bvshl #b000000001 (offset x y))) #b000000000)))
(define-fun reach ((m (_ BitVec 9)) (x (_ BitVec 2)) (y (_ BitVec 2))) Bool
 (or (= x y) (edge m x y)
     (and (edge m x #b00) (edge m #b00 y))
     (and (edge m x #b01) (edge m #b01 y))
     (and (edge m x #b10) (edge m #b10 y))))
(define-fun same ((x (_ BitVec 2)) (y (_ BitVec 2))) Bool (and (reach g x y) (reach g y x)))
; Mutual reachability is transitive.
(push) (assert (same a b)) (assert (same b c)) (assert (not (same a c))) (check-sat) (pop)
; All members of a component have identical reachable nodes.
(push) (assert (same a b)) (assert (distinct (reach g a c) (reach g b c))) (check-sat) (pop)
; A three-component directed cycle cannot survive SCC condensation.
(push) (assert (edge g a b)) (assert (edge g b c)) (assert (edge g c a)) (assert (not (same a b))) (check-sat) (pop)
; Toggling an outgoing edge of b cannot change reachability to b.
(define-fun changed () (_ BitVec 9) (bvxor g (bvshl #b000000001 (offset b c))))
(push) (assert (distinct (reach g a b) (reach changed a b))) (check-sat) (pop)
; Nonvacuity: distinct nodes can belong to one SCC.
(push) (assert (distinct a b)) (assert (same a b)) (check-sat) (pop)
; Nonvacuity: one-way dependencies between distinct SCCs exist.
(push) (assert (reach g a b)) (assert (not (reach g b a))) (check-sat) (pop)
