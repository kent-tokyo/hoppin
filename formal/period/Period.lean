import Std

namespace Hoppin.Period

/-- A period is represented by its ordinal in a fixed granularity. -/
def contains (periods : List Nat) (day : Nat) : Prop := day ∈ periods

def inRange (first last day : Nat) : Prop := first ≤ day ∧ day ≤ last

theorem permutation_preserves_membership (xs ys : List Nat) (h : xs.Perm ys) (x : Nat) :
    contains xs x ↔ contains ys x := by
  exact h.mem_iff

theorem duplicate_preserves_membership (xs : List Nat) (x y : Nat) :
    contains (y :: y :: xs) x ↔ contains (y :: xs) x := by
  simp [contains]

theorem adjacent_ranges (a b c x : Nat) (h : b + 1 = c) (ha : a ≤ c) :
    (inRange a b x ∨ inRange c c x) ↔ inRange a c x := by
  unfold inRange
  omega

theorem separated_ranges (a b c d x : Nat) (hx : b < x ∧ x < c) :
    ¬ (inRange a b x ∨ inRange c d x) := by
  unfold inRange
  omega

theorem half_open (first last x : Nat) :
    inRange first last x ↔ first ≤ x ∧ x < last + 1 := by
  unfold inRange
  omega

theorem year_months (year month : Nat) :
    year * 12 ≤ month ∧ month < (year + 1) * 12 ↔
      ∃ offset, offset < 12 ∧ month = year * 12 + offset := by
  constructor
  · intro h
    exact ⟨month - year * 12, by omega, by omega⟩
  · rintro ⟨offset, h, rfl⟩
    omega

/-- A range list is interpreted by inclusive endpoints. -/
def covered : List (Nat × Nat) → Nat → Prop
  | [], _ => False
  | (a, b) :: tail, x => inRange a b x ∨ covered tail x

/-- Extending one interval by an adjacent point preserves its members. -/
theorem extend_range (a b c x : Nat) (tail : List (Nat × Nat))
    (adjacent : b + 1 = c) (ordered : a ≤ c) :
    covered ((a, b) :: (c, c) :: tail) x ↔ covered ((a, c) :: tail) x := by
  simp only [covered]
  rw [← adjacent_ranges a b c x adjacent ordered]
  simp only [or_assoc]

end Hoppin.Period
