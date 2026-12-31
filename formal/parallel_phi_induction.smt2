; Pointwise local induction laws for a parallel-copy scheduler, arbitrary n.
; O maps slots to original value identities. S maps pending destinations to
; current source slots, R maps each destination to its required original slot.
; P records pending destinations. Scratch is slot n. The observer k is arbitrary.
; This proves local preservation under the stated premises, not global termination
; or that the production scheduler satisfies every premise.
(set-logic QF_AUFLIA)
(set-option :timeout 10000)
(declare-const n Int)
(declare-const k Int)
(declare-const d Int)
(declare-const O (Array Int Int))
(declare-const S (Array Int Int))
(declare-const R (Array Int Int))
(declare-const P (Array Int Bool))
(define-fun inv ((o (Array Int Int)) (s (Array Int Int)) (pending (Array Int Bool)) (i Int)) Bool
  (ite (select pending i) (= (select o (select s i)) (select R i))
       (= (select o i) (select R i))))
(assert (and (> n 0) (<= 0 k) (< k n) (<= 0 d) (< d n) (select P d)))
(assert (and (inv O S P k) (inv O S P d)))
; Legal free move: no *remaining* pending destination uses d as a source.
(define-fun free-local () Bool (=> (and (select P k) (distinct k d)) (distinct (select S k) d)))
(define-fun Omove () (Array Int Int) (store O d (select O (select S d))))
(define-fun Pmove () (Array Int Bool) (store P d false))
(echo "free_move_preserves_observer")
(push) (assert free-local) (assert (not (inv Omove S Pmove k))) (check-sat) (pop)
(echo "free_move_completes_destination")
(push) (assert free-local) (assert (distinct (select Omove d) (select R d))) (check-sat) (pop)
; Cycle save: scratch not live; redirect every pending use of the saved slot.
(define-fun Osave () (Array Int Int) (store O n (select O d)))
(define-fun source-new () Int (ite (and (select P k) (= (select S k) d)) n (select S k)))
(define-fun Ssave () (Array Int Int) (store S k source-new))
(define-fun scratch-free () Bool (=> (select P k) (distinct (select S k) n)))
(echo "cycle_save_preserves_observer")
(push) (assert scratch-free) (assert (not (inv Osave Ssave P k))) (check-sat) (pop)
(echo "cycle_save_preserves_completed_slots")
(push) (assert (not (select P k))) (assert (distinct (select Osave k) (select O k))) (check-sat) (pop)
(echo "cycle_save_releases_dependency_on_saved_slot")
(push) (assert (select P k)) (assert (= source-new d)) (check-sat) (pop)
(echo "mutant_free_move_overwrites_live_source")
(push) (assert (not free-local)) (assert (not (inv Omove S Pmove k))) (check-sat) (pop)
(echo "mutant_save_without_redirect")
(push) (assert (and (select P k) (distinct k d) (= (select S k) d) scratch-free))
(assert (not (inv (store Osave d (select O (select S d))) S Pmove k))) (check-sat) (pop)
(echo "mutant_overwrites_live_scratch")
(push) (assert (not scratch-free)) (assert (not (inv Osave Ssave P k))) (check-sat) (pop)
(echo "premises_feasible")
(check-sat)
