import Std

namespace Hoppin.Replace

structure Row where
  period : Nat
  value : Nat
  deriving DecidableEq, BEq, Repr

def replacement (selected : Nat → Bool) (old incoming : List Row) : List Row :=
  old.filter (fun r => !selected r.period) ++ incoming

def onlySelected (selected : Nat → Bool) (rows : List Row) : Prop :=
  ∀ r ∈ rows, selected r.period = true

theorem outside_unchanged (selected : Nat → Bool) (old incoming : List Row)
    (valid : onlySelected selected incoming) :
    (replacement selected old incoming).filter (fun r => !selected r.period) =
      old.filter (fun r => !selected r.period) := by
  simp only [replacement, List.filter_append]
  have empty : incoming.filter (fun r => !selected r.period) = [] := by
    apply List.filter_eq_nil_iff.mpr
    intro r hr
    simp [valid r hr]
  rw [empty, List.append_nil]
  simp

theorem selected_matches_input (selected : Nat → Bool) (old incoming : List Row)
    (valid : onlySelected selected incoming) :
    (replacement selected old incoming).filter (fun r => selected r.period) = incoming := by
  simp only [replacement, List.filter_append]
  have empty : (old.filter (fun r => !selected r.period)).filter (fun r => selected r.period) = [] := by
    apply List.filter_eq_nil_iff.mpr
    intro r hr
    have h := (List.mem_filter.mp hr).2
    simp at h
    simp [h]
  have all : incoming.filter (fun r => selected r.period) = incoming := by
    apply List.filter_eq_self.mpr
    intro r hr
    exact valid r hr
  rw [empty, all]
  rfl

theorem idempotent (selected : Nat → Bool) (old incoming : List Row)
    (valid : onlySelected selected incoming) :
    replacement selected (replacement selected old incoming) incoming = replacement selected old incoming := by
  simp only [replacement]
  rw [show (old.filter (fun r => !selected r.period) ++ incoming).filter (fun r => !selected r.period) =
      old.filter (fun r => !selected r.period) from outside_unchanged selected old incoming valid]

theorem disjoint_commute (a b : Nat → Bool) (old left right : List Row)
    (leftValid : onlySelected a left) (rightValid : onlySelected b right)
    (disjoint : ∀ p, a p = true → b p = false)
    (disjointReverse : ∀ p, b p = true → a p = false) :
    (replacement b (replacement a old left) right).Perm
      (replacement a (replacement b old right) left) := by
  have leftKeep : left.filter (fun r => !b r.period) = left := by
    apply List.filter_eq_self.mpr
    intro r hr
    simp [disjoint r.period (leftValid r hr)]
  have rightKeep : right.filter (fun r => !a r.period) = right := by
    apply List.filter_eq_self.mpr
    intro r hr
    simp [disjointReverse r.period (rightValid r hr)]
  simp only [replacement, List.filter_append, leftKeep, rightKeep]
  have filters : (old.filter (fun r => !a r.period)).filter (fun r => !b r.period) =
      (old.filter (fun r => !b r.period)).filter (fun r => !a r.period) := by
    simp [List.filter_filter, Bool.and_comm]
  rw [filters]
  simp only [List.append_assoc]
  exact List.Perm.append_left _ (List.perm_append_comm : (left ++ right).Perm (right ++ left))

end Hoppin.Replace
