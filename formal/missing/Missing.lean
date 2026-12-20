import Std

namespace Hoppin.Missing

inductive Policy where
  | error | skip | delete
  deriving DecidableEq, Repr

inductive Action where
  | preserve | load | clear
  deriving DecidableEq, Repr

/-- One period's action. `hasMissing` describes the entire request. -/
def action (policy : Policy) (hasMissing requested present : Bool) : Option Action :=
  if policy == .error && hasMissing then none
  else if !requested then some .preserve
  else if present then some .load
  else if policy == .delete then some .clear
  else some .preserve

theorem error_aborts (requested present : Bool) :
    action .error true requested present = none := by
  simp [action]

theorem skip_missing_preserves (hasMissing requested : Bool) :
    action .skip hasMissing requested false = some .preserve := by
  cases requested <;> simp [action]

theorem clear_requires_delete (policy : Policy) (hasMissing requested present : Bool)
    (h : action policy hasMissing requested present = some .clear) : policy = .delete := by
  cases policy <;> cases hasMissing <;> cases requested <;> cases present <;> simp [action] at *

theorem outside_preserved (policy : Policy) (hasMissing present : Bool)
    (h : ¬ (policy = .error ∧ hasMissing = true)) :
    action policy hasMissing false present = some .preserve := by
  cases policy <;> cases hasMissing <;> simp_all [action]

theorem selected_present_loaded (policy : Policy) (hasMissing : Bool)
    (h : ¬ (policy = .error ∧ hasMissing = true)) :
    action policy hasMissing true true = some .load := by
  cases policy <;> cases hasMissing <;> simp_all [action]

theorem selected_missing_deleted (hasMissing : Bool) :
    action .delete hasMissing true false = some .clear := by
  cases hasMissing <;> simp [action]

/-- A successful decision cannot both load, clear and preserve a period. -/
theorem actions_are_exclusive (policy : Policy) (hasMissing requested present : Bool) :
    (action policy hasMissing requested present = some .load →
      action policy hasMissing requested present ≠ some .clear ∧
      action policy hasMissing requested present ≠ some .preserve) ∧
    (action policy hasMissing requested present = some .clear →
      action policy hasMissing requested present ≠ some .preserve) := by
  constructor
  · intro loaded
    rw [loaded]
    simp
  · intro cleared
    rw [cleared]
    simp

end Hoppin.Missing
