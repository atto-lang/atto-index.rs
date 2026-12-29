; Per-definition membership laws for MAY reaching definitions.
; Each Boolean denotes membership of an arbitrary definition in one binding.
; Reachability is separate from the set, including a reachable empty set.
; Quantification is by arbitrary Boolean assignments, not graph enumeration.
(set-logic QF_UF)
(define-fun transfer ((live Bool) (member Bool) (writes Bool) (gen Bool)) Bool
  (and live (ite writes gen member)))
(declare-const l Bool)
(declare-const r Bool)
(declare-const x Bool)
(declare-const y Bool)
(declare-const w Bool)
(declare-const v Bool)
(declare-const g Bool)
(declare-const h Bool)
; Normalize unreachable input sets to empty membership.
(assert (and (=> x l) (=> y r)))
(check-sat)
; Transfer monotonicity in reachability and input membership.
(push)
(assert (and (=> l r) (=> x y)))
(assert (and (transfer l x w g) (not (transfer r y w g))))
(check-sat)
(pop)
; Distributivity over the union of reachable predecessor states.
(push)
(assert (distinct (transfer (or l r) (or x y) w g)
                  (or (transfer l x w g) (transfer r y w g))))
(check-sat)
(pop)
; Unreachable blocks cannot invent a definition, even at a write.
(push)
(assert (transfer false x true g))
(check-sat)
(pop)
; A write kills all previous definitions except the generated occurrence.
(push)
(assert (distinct (transfer l x true g) (and l g)))
(check-sat)
(pop)
; Ordered two-operation composition: the last actual write wins.
(push)
(assert (distinct (transfer l (transfer l x w g) v h)
                  (and l (ite v h (ite w g x)))))
(check-sat)
(pop)
; Induction step: a monotone transfer preserves inclusion in an upper bound.
; This is a local invariant, not a proof of the entire fixed-point algorithm.
(push)
(assert (and (=> l r) (=> x y) (=> (transfer r y w g) y)))
(assert (and (transfer l x w g) (not y)))
(check-sat)
(pop)
; Mutants: omitted reachability, omitted kill, first-write-wins and dropped join.
(push)
(assert (and (not l) g))
(assert (distinct (ite w g x) (transfer l x w g)))
(check-sat)
(pop)
(push)
(assert (and l x w (not g)))
(assert (distinct (and l (or x g)) (transfer l x w g)))
(check-sat)
(pop)
(push)
(assert (and l w v g (not h)))
(assert (distinct (transfer l x w g) (transfer l (transfer l x w g) v h)))
(check-sat)
(pop)
(push)
(assert (and r y (not l) (not w)))
(assert (distinct (transfer l x w g) (transfer (or l r) (or x y) w g)))
(check-sat)
(pop)
