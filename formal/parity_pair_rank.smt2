; Canonical lexicographic pair ranks for 3..9 producer labels.
; Abstract integer model of itertools.combinations ordering, not attestation.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const i Int)
(declare-const j Int)
(declare-const u Int)
(declare-const v Int)
(declare-const k Int)
(assert (<= 3 n 9))
(define-fun total ((n Int)) Int
  (ite (= n 3) 3 (ite (= n 4) 6 (ite (= n 5) 10
  (ite (= n 6) 15 (ite (= n 7) 21 (ite (= n 8) 28 36)))))))
(define-fun valid ((n Int) (a Int) (b Int)) Bool
  (and (<= 0 a) (< a b) (< b n)))
(define-fun rank ((n Int) (a Int) (b Int)) Int
  (ite (= a 0) (- b 1) (ite (= a 1) (- (+ n b) 3)
  (ite (= a 2) (- (+ (* 2 n) b) 6) (ite (= a 3) (- (+ (* 3 n) b) 10)
  (ite (= a 4) (- (+ (* 4 n) b) 15) (ite (= a 5) (- (+ (* 5 n) b) 21)
  (ite (= a 6) (- (+ (* 6 n) b) 28) (- (+ (* 7 n) b) 36)))))))))
(define-fun inv-a ((n Int) (r Int)) Int
  (ite (< r (- n 1)) 0 (ite (< r (- (* 2 n) 3)) 1
  (ite (< r (- (* 3 n) 6)) 2 (ite (< r (- (* 4 n) 10)) 3
  (ite (< r (- (* 5 n) 15)) 4 (ite (< r (- (* 6 n) 21)) 5 (ite (< r (- (* 7 n) 28)) 6 7))))))))
(define-fun inv-b ((n Int) (r Int)) Int
  (let ((a (inv-a n r))) (+ a 1 (- r (rank n a (+ a 1))))))
; All admitted ranks are in range.
(push) (assert (valid n i j)) (assert (not (and (<= 0 (rank n i j)) (< (rank n i j) (total n))))) (check-sat) (pop)
; Two distinct ordered pairs cannot alias a receipt slot.
(push) (assert (and (valid n i j) (valid n u v) (or (distinct i u) (distinct j v)))) (assert (= (rank n i j) (rank n u v))) (check-sat) (pop)
; Lexicographic ordering matches the canonical receipt ordering.
(push) (assert (and (valid n i j) (valid n u v) (or (< i u) (and (= i u) (< j v))))) (assert (>= (rank n i j) (rank n u v))) (check-sat) (pop)
; Every slot has a valid inverse pair with the same rank (surjectivity).
(push) (assert (and (<= 0 k) (< k (total n)))) (assert (not (and (valid n (inv-a n k) (inv-b n k)) (= k (rank n (inv-a n k) (inv-b n k)))))) (check-sat) (pop)
; Round-trip on every admitted pair.
(push) (assert (valid n i j)) (assert (or (distinct i (inv-a n (rank n i j))) (distinct j (inv-b n (rank n i j))))) (check-sat) (pop)
; Negative control: a sum-based rank aliases distinct valid pairs.
(push) (assert (and (valid n i j) (valid n u v) (or (distinct i u) (distinct j v)))) (assert (= (+ i j) (+ u v))) (check-sat) (pop)
; Negative control: permitting reversed endpoints admits an invalid pair.
(push) (assert (and (<= 0 j) (< j i) (< i n))) (assert (not (valid n i j))) (check-sat) (pop)
