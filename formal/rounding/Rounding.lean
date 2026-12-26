/-!
The rounding functions of expressions (`round` and its relatives in
crates/hoppin-engine/src/funcs.rs), on whole numbers: a number `n` of the
smallest unit is rounded to a multiple of `d` units.
-/
namespace Hoppin.Rounding

inductive Mode where
  | halfAway   -- `round`
  | halfEven   -- `round_half_even`
  | up         -- `round_up`: away from zero
  | down       -- `round_down`: toward zero
  | halfUp     -- `hop_round`: a half goes toward plus infinity
  deriving DecidableEq, Repr

/-- Whether the magnitude goes to the next multiple. -/
def away (mode : Mode) (negative : Bool) (q r d : Nat) : Bool :=
  match mode with
  | .halfAway => decide (d ≤ 2 * r)
  | .halfEven => decide (d < 2 * r) || (decide (2 * r = d) && q % 2 == 1)
  | .up => decide (0 < r)
  | .down => false
  | .halfUp => if negative then decide (d < 2 * r) else decide (d ≤ 2 * r)

/-- The magnitude, in multiples of `d`. -/
def steps (mode : Mode) (negative : Bool) (a d : Nat) : Nat :=
  a / d + (if away mode negative (a / d) (a % d) d then 1 else 0)

/-- `n` rounded to a multiple of `d`, in multiples of `d`. -/
def round (mode : Mode) (d : Nat) (n : Int) : Int :=
  if n < 0 then -(steps mode true n.natAbs d : Int) else (steps mode false n.natAbs d : Int)

/-! ## Proofs -/

/-- A multiple stays as it is. -/
theorem multiple_unchanged (mode : Mode) (neg : Bool) (k d : Nat) (hd : 0 < d) :
    steps mode neg (k * d) d = k := by
  have hq : k * d / d = k := Nat.mul_div_cancel k hd
  have hr : k * d % d = 0 := Nat.mul_mod_left k d
  have h0 : ¬ d ≤ 0 := by omega
  cases mode <;> cases neg <;> simp [steps, away, hq, hr, h0] <;> omega

/-- The result is one of the two multiples around the number. -/
theorem neighbour (mode : Mode) (neg : Bool) (a d : Nat) :
    steps mode neg a d = a / d ∨ steps mode neg a d = a / d + 1 := by
  unfold steps
  split <;> omega

/-- Rounding to the nearest is off by half a unit at most. -/
theorem half_modes_nearest (mode : Mode) (neg : Bool) (a d : Nat) (hd : 0 < d)
    (hm : mode = .halfAway ∨ mode = .halfEven ∨ mode = .halfUp) :
    2 * (steps mode neg a d * d) ≤ 2 * a + d ∧ 2 * a ≤ 2 * (steps mode neg a d * d) + d := by
  have hr := Nat.mod_lt a hd
  have hsum := Nat.div_add_mod a d
  rw [Nat.mul_comm] at hsum
  unfold steps
  split
  · rename_i h
    have : d ≤ 2 * (a % d) := by
      rcases hm with rfl | rfl | rfl <;> cases neg <;> simp [away] at h <;> omega
    rw [Nat.add_mul, Nat.one_mul]
    omega
  · rename_i h
    have : 2 * (a % d) ≤ d := by
      rcases hm with rfl | rfl | rfl <;> cases neg <;> simp [away] at h <;> omega
    rw [Nat.add_zero]
    omega

/-- `round_down` never grows the magnitude, `round_up` never shrinks it,
    and both are off by less than one unit. -/
theorem directed (neg : Bool) (a d : Nat) (hd : 0 < d) :
    (steps .down neg a d * d ≤ a ∧ a < steps .down neg a d * d + d) ∧
    (a ≤ steps .up neg a d * d ∧ steps .up neg a d * d < a + d) := by
  have hr := Nat.mod_lt a hd
  have hsum := Nat.div_add_mod a d
  rw [Nat.mul_comm] at hsum
  constructor
  · simp [steps, away]
    omega
  · unfold steps
    split
    · rename_i h
      simp [away] at h
      rw [Nat.add_mul, Nat.one_mul]
      omega
    · rename_i h
      simp [away] at h
      rw [Nat.add_zero]
      omega

/-- Except for `hop_round`, a negative number rounds as its positive one. -/
theorem symmetric (mode : Mode) (h : mode ≠ .halfUp) (d : Nat) (hd : 0 < d) (n : Int) :
    round mode d (-n) = -round mode d n := by
  have same : ∀ a, steps mode true a d = steps mode false a d := by
    intro a
    cases mode <;> simp_all [steps, away]
  have zero : steps mode false 0 d = 0 := by
    simpa using multiple_unchanged mode false 0 d hd
  unfold round
  rw [Int.natAbs_neg]
  by_cases h0 : n = 0
  · subst h0
    simp [zero]
  · by_cases hn : n < 0
    · have : ¬ -n < 0 := by omega
      rw [ite_eq_right this, ite_eq_left hn, same, Int.neg_neg]
    · have : -n < 0 := by omega
      rw [ite_eq_left this, ite_eq_right hn, same]

/-- A larger magnitude never rounds to a smaller one. -/
theorem monotone (mode : Mode) (neg : Bool) (a b d : Nat) (h : a ≤ b) :
    steps mode neg a d ≤ steps mode neg b d := by
  have hq : a / d ≤ b / d := Nat.div_le_div_right h
  rcases Nat.lt_or_eq_of_le hq with lt | eq
  · rcases neighbour mode neg a d with ha | ha <;>
      rcases neighbour mode neg b d with hb | hb <;> omega
  · have hr : a % d ≤ b % d := by
      have ha := Nat.div_add_mod a d
      have hb := Nat.div_add_mod b d
      rw [eq] at ha
      omega
    have up : away mode neg (b / d) (a % d) d = true →
        away mode neg (b / d) (b % d) d = true := by
      cases mode <;> cases neg <;> simp [away] <;> omega
    unfold steps
    rw [eq]
    split
    · rename_i h'
      simp [up h']
    · omega

end Hoppin.Rounding
