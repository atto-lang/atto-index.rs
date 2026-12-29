; Bounded algebraic proof for two predecessor edges and two destination slots.
; A row is an incoming edge; a column is a destination phi parameter.
; Values and type codes are arbitrary integers, not a finite sample of IDs.
(set-logic QF_UFLIA)
(declare-fun ty (Int) Int)
(declare-const e00 Int)
(declare-const e01 Int)
(declare-const e10 Int)
(declare-const e11 Int)
(declare-const t0 Int)
(declare-const t1 Int)
(declare-const x Int)
(define-fun edge_typed () Bool
  (and (= (ty e00) t0) (= (ty e01) t1)
       (= (ty e10) t0) (= (ty e11) t1)))
(define-fun phi_typed () Bool
  (and (= (ty e00) t0) (= (ty e10) t0)
       (= (ty e01) t1) (= (ty e11) t1)))
(define-fun edge_count () Int
  (+ (ite (= x e00) 1 0) (ite (= x e01) 1 0)
     (ite (= x e10) 1 0) (ite (= x e11) 1 0)))
(define-fun phi_count () Int
  (+ (ite (= x e00) 1 0) (ite (= x e10) 1 0)
     (ite (= x e01) 1 0) (ite (= x e11) 1 0)))
; A valid typed edge matrix cannot transpose to an invalid phi matrix.
(push)
(assert (distinct edge_typed phi_typed))
(check-sat)
(pop)
; Every arbitrary definition ID has the same multiplicity after transpose.
(push)
(assert (distinct edge_count phi_count))
(check-sat)
(pop)
; Mutation control: using the wrong slot may create an invalid typed phi.
(push)
(assert edge_typed)
(assert (distinct t0 t1))
(assert (distinct (ty e01) t0))
(check-sat)
(pop)
; Mutation control: duplicating the first edge payload in place of the second
; can change the definition-use multiplicity even for well-typed inputs.
(push)
(assert edge_typed)
(assert (distinct edge_count
  (+ (* 2 (ite (= x e00) 1 0)) (* 2 (ite (= x e01) 1 0)))))
(check-sat)
(pop)
