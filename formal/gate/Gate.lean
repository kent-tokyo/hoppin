/-! The limit of a rate rule of `quality-gate`
(`crates/hoppin-engine/src/reliability/gate.rs`). The rate `n / d` is
rounded to 28 decimal places before it is compared with the limit. -/

namespace Hoppin.Gate

/-- `n / d` in units of `1 / s`, to the nearest. -/
def rounded (s n d : Nat) : Nat := (2 * n * s + d) / (2 * d)

/-- A limit of `t / q`, with `s = q * m`: comparing the rounded rate gives
the answer of the exact fraction, as long as `d < m`. -/
theorem exact (n d t q m : Nat) (hd : 0 < d) (hm : d < m) :
    (t * m < rounded (q * m) n d ↔ t * d < n * q) ∧
    (rounded (q * m) n d < t * m ↔ n * q < t * d) := by
  have h2 : 0 < 2 * d := by omega
  have value : 2 * n * (q * m) = 2 * ((n * q) * m) := by
    simp only [Nat.mul_assoc]
  have limit : t * m * (2 * d) = 2 * ((t * d) * m) := by
    simp only [Nat.mul_comm, Nat.mul_assoc, Nat.mul_left_comm]
  have gt : t * d < n * q → t * m < rounded (q * m) n d := by
    intro h
    have step : (t * d) * m + m ≤ (n * q) * m := by
      have := Nat.mul_le_mul_right m h
      rwa [Nat.succ_mul] at this
    have e : (t * m + 1) * (2 * d) = 2 * ((t * d) * m) + 2 * d := by
      rw [Nat.add_mul, Nat.one_mul, limit]
    have : t * m + 1 ≤ rounded (q * m) n d := by
      unfold rounded
      rw [Nat.le_div_iff_mul_le h2, e, value]
      omega
    omega
  have lt : n * q < t * d → rounded (q * m) n d < t * m := by
    intro h
    have step : (n * q) * m + m ≤ (t * d) * m := by
      have := Nat.mul_le_mul_right m h
      rwa [Nat.succ_mul] at this
    unfold rounded
    rw [Nat.div_lt_iff_lt_mul h2, limit, value]
    omega
  have eq : n * q = t * d → rounded (q * m) n d = t * m := by
    intro h
    unfold rounded
    rw [value, h, ← limit, Nat.add_comm, Nat.add_mul_div_right _ _ h2,
      Nat.div_eq_of_lt (by omega), Nat.zero_add]
  refine ⟨⟨fun h => ?_, gt⟩, ⟨fun h => ?_, lt⟩⟩
  · rcases Nat.lt_trichotomy (t * d) (n * q) with c | c | c
    · exact c
    · have := eq c.symm; omega
    · have := lt c; omega
  · rcases Nat.lt_trichotomy (n * q) (t * d) with c | c | c
    · exact c
    · have := eq c; omega
    · have := gt c; omega

/-- Whether the rule fails, for a limit with `places` decimal places. -/
def fails (upper : Bool) (n d t places : Nat) : Bool :=
  let value := rounded (10 ^ 28) n d
  let limit := t * 10 ^ (28 - places)
  if upper then limit < value else value < limit

/-- A rate rule fails exactly when the true fraction is past the limit, for
limits of up to 9 decimal places and fewer than `10 ^ 19` rows. -/
theorem fails_exactly (upper : Bool) (n d t places : Nat) (hd : 0 < d)
    (hp : places ≤ 9) (hrows : d < 10 ^ 19) :
    fails upper n d t places =
      if upper then decide (t * d < n * 10 ^ places) else decide (n * 10 ^ places < t * d) := by
  have s : 10 ^ 28 = 10 ^ places * 10 ^ (28 - places) := by
    rw [← Nat.pow_add]; congr 1; omega
  have hm : d < 10 ^ (28 - places) :=
    Nat.lt_of_lt_of_le hrows (Nat.pow_le_pow_right (by omega) (by omega))
  have h := exact n d t (10 ^ places) (10 ^ (28 - places)) hd hm
  rw [← s] at h
  unfold fails
  cases upper
  · simp only [Bool.false_eq_true, if_false, decide_eq_decide]; exact h.2
  · simp only [if_true, decide_eq_decide]; exact h.1

end Hoppin.Gate
