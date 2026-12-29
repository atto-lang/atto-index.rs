; Singleton-operand branch refinement, mathematical interval contract only.
; Integer endpoints may move outside i64 temporarily to detect empty branches.
(set-logic QF_LIA)
(define-fun MIN () Int (- 9223372036854775808))
(define-fun MAX () Int 9223372036854775807)
(define-fun min ((a Int) (b Int)) Int (ite (< a b) a b))
(define-fun max ((a Int) (b Int)) Int (ite (> a b) a b))
(declare-const lo Int)
(declare-const hi Int)
(declare-const x Int)
(declare-const k Int)
(assert (and (<= MIN lo x hi MAX) (<= MIN k MAX)))
; Nonvacuity.
(check-sat)
; Every feasible taken edge retains its concrete value, including boundaries.
(push) (assert (< x k)) (assert (not (<= lo x (min hi (- k 1))))) (check-sat) (pop)
(push) (assert (<= x k)) (assert (not (<= lo x (min hi k)))) (check-sat) (pop)
(push) (assert (> x k)) (assert (not (<= (max lo (+ k 1)) x hi))) (check-sat) (pop)
(push) (assert (>= x k)) (assert (not (<= (max lo k) x hi))) (check-sat) (pop)
(push) (assert (= x k)) (assert (not (<= (max lo k) x (min hi k)))) (check-sat) (pop)
(push) (assert (distinct x k))
(assert (not (<= (ite (= lo k) (+ lo 1) lo) x (ite (and (distinct lo k) (= hi k)) (- hi 1) hi))))
(check-sat) (pop)
; Complement and reverse maps used for false edges and swapped operands.
(push)
(assert (or (distinct (not (< x k)) (>= x k))
            (distinct (not (<= x k)) (> x k))
            (distinct (not (> x k)) (<= x k))
            (distinct (not (>= x k)) (< x k))
            (distinct (not (= x k)) (distinct x k))
            (distinct (not (distinct x k)) (= x k))))
(check-sat) (pop)
(push)
(assert (or (distinct (< x k) (> k x))
            (distinct (<= x k) (>= k x))
            (distinct (> x k) (< k x))
            (distinct (>= x k) (<= k x))
            (distinct (= x k) (= k x))
            (distinct (distinct x k) (distinct k x))))
(check-sat) (pop)
; False-edge refinement and swapped-operand refinement therefore retain every
; feasible concrete value; composition preserves membership. Empty intervals
; cannot have a feasible witness under any corresponding branch predicate.
; Mutants: too-tight strict bound, wrong complement, dropping interior values.
(push) (assert (< x k)) (assert (> x (min hi (- k 2)))) (check-sat) (pop)
(push) (assert (distinct (not (< x k)) (> x k))) (check-sat) (pop)
(push) (assert (and (< lo k hi) (distinct x k))) (assert (< x (+ k 1))) (check-sat) (pop)
