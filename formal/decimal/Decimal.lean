/-! Hoppin compares and keys numbers by a normal form of their text
(`canonical` in `crates/hoppin-core/src/sql/coerce.rs`). Two numbers get the
same form exactly when they are the same number, however long they are. -/
namespace Hoppin.Decimal

/-- A plain decimal: sign, digits before the point, digits after it. -/
structure Num where
  negative : Bool
  int : List (Fin 10)
  frac : List (Fin 10)
deriving DecidableEq, Repr

/-- The digits read as a whole number. -/
def nat : List (Fin 10) → Nat
  | [] => 0
  | d :: rest => d.val * 10 ^ rest.length + nat rest

/-- The number times `10 ^ frac.length`. -/
def units (n : Num) : Int :=
  if n.negative then -(nat (n.int ++ n.frac) : Int) else nat (n.int ++ n.frac)

/-- The same number, compared without fractions. -/
def Same (a b : Num) : Prop :=
  units a * (10 ^ b.frac.length : Nat) = units b * (10 ^ a.frac.length : Nat)

def trimLeft (l : List (Fin 10)) : List (Fin 10) := l.dropWhile (· == 0)

def trimRight (l : List (Fin 10)) : List (Fin 10) := (trimLeft l.reverse).reverse

/-- `canonical`: no leading or trailing zeros, and zero has no sign. -/
def canon (n : Num) : Num :=
  let int := trimLeft n.int
  let frac := trimRight n.frac
  ⟨n.negative && !(int.isEmpty && frac.isEmpty), int, frac⟩

/-! ## Digits -/

theorem nat_lt : ∀ l : List (Fin 10), nat l < 10 ^ l.length
  | [] => by simp [nat]
  | d :: rest => by
    have ih := nat_lt rest
    have : d.val * 10 ^ rest.length ≤ 9 * 10 ^ rest.length :=
      Nat.mul_le_mul_right _ (by omega)
    simp only [nat, List.length_cons, Nat.pow_succ]
    omega

theorem nat_append : ∀ a b : List (Fin 10), nat (a ++ b) = nat a * 10 ^ b.length + nat b
  | [], b => by simp [nat]
  | d :: rest, b => by
    simp only [List.cons_append, nat, nat_append rest b, List.length_append, Nat.pow_add,
      Nat.add_mul, Nat.mul_assoc]
    omega

theorem nat_zeros (k : Nat) : nat (List.replicate k 0) = 0 := by
  induction k with
  | zero => rfl
  | succ k ih => simp [List.replicate_succ, nat, ih]

theorem head_of (q r p : Nat) (pos : 0 < p) (h : r < p) : (q * p + r) / p = q := by
  rw [Nat.add_comm, Nat.add_mul_div_right _ _ pos, Nat.div_eq_of_lt h, Nat.zero_add]

/-- Digit lists of one length with one value are the same list. -/
theorem nat_inj : ∀ a b : List (Fin 10), a.length = b.length → nat a = nat b → a = b
  | [], [], _, _ => rfl
  | x :: xs, y :: ys, len, h => by
    have len' : xs.length = ys.length := by simpa using len
    simp only [nat, len'] at h
    have hx : nat xs < 10 ^ ys.length := len' ▸ nat_lt xs
    have hy := nat_lt ys
    have pos : 0 < 10 ^ ys.length := Nat.pow_pos (by omega)
    have hd : x.val = y.val := by
      have := congrArg (· / 10 ^ ys.length) h
      simp only [head_of _ _ _ pos hx, head_of _ _ _ pos hy] at this
      exact this
    have ht : nat xs = nat ys := by rw [hd] at h; omega
    rw [Fin.ext hd, nat_inj xs ys len' ht]

/-- A list that does not start with zero is at least `10 ^ (length - 1)`, so
    two such lists of one value are the same. -/
def NoLead (l : List (Fin 10)) : Prop := ∀ d rest, l = d :: rest → d ≠ 0

theorem nat_ge (d : Fin 10) (rest : List (Fin 10)) (h : d ≠ 0) :
    10 ^ rest.length ≤ nat (d :: rest) := by
  have : 1 ≤ d.val := by
    have : d.val ≠ 0 := fun e => h (Fin.ext e)
    omega
  have := Nat.mul_le_mul_right (10 ^ rest.length) this
  simp only [nat]
  omega

theorem noLead_inj (a b : List (Fin 10)) (ha : NoLead a) (hb : NoLead b) (h : nat a = nat b) :
    a = b := by
  have length_le : ∀ x y : List (Fin 10), NoLead x → nat x = nat y → x.length ≤ y.length := by
    intro x y hx e
    cases x with
    | nil => simp
    | cons d rest =>
      have low := nat_ge d rest (hx d rest rfl)
      have high := nat_lt y
      have : 10 ^ rest.length < 10 ^ y.length := by omega
      have := (Nat.pow_lt_pow_iff_right (by omega : 1 < 10)).1 this
      simp; omega
  exact nat_inj a b (Nat.le_antisymm (length_le a b ha h) (length_le b a hb h.symm)) h

theorem trimLeft_noLead (l : List (Fin 10)) : NoLead (trimLeft l) := by
  induction l with
  | nil => intro d rest h; simp [trimLeft] at h
  | cons x xs ih =>
    intro d rest h
    unfold trimLeft at h ih
    by_cases hx : x = 0
    · simp [hx] at h
      exact ih d rest h
    · simp [hx] at h
      exact h.1 ▸ hx

theorem nat_trimLeft (l : List (Fin 10)) : nat (trimLeft l) = nat l := by
  induction l with
  | nil => rfl
  | cons x xs ih =>
    unfold trimLeft at ih ⊢
    by_cases hx : x = 0
    · simp [hx, nat, ih]
    · simp [hx]

/-- Trimming on the right removes zeros only. -/
theorem trimRight_split (l : List (Fin 10)) : ∃ k, l = trimRight l ++ List.replicate k 0 := by
  have left : ∀ m : List (Fin 10), ∃ k, m = List.replicate k 0 ++ trimLeft m := by
    intro m
    induction m with
    | nil => exact ⟨0, rfl⟩
    | cons x xs ih =>
      obtain ⟨k, hk⟩ := ih
      unfold trimLeft at hk ⊢
      by_cases hx : x = 0
      · refine ⟨k + 1, ?_⟩
        simp only [List.dropWhile_cons, hx, beq_self_eq_true, ite_true, List.replicate_succ,
          List.cons_append]
        rw [← hk]
      · exact ⟨0, by simp [hx]⟩
  obtain ⟨k, hk⟩ := left l.reverse
  refine ⟨k, ?_⟩
  have := congrArg List.reverse hk
  simpa [trimRight] using this

/-- The last digit after trimming is not zero. -/
def NoTail (l : List (Fin 10)) : Prop := NoLead l.reverse

theorem trimRight_noTail (l : List (Fin 10)) : NoTail (trimRight l) := by
  unfold NoTail trimRight
  rw [List.reverse_reverse]
  exact trimLeft_noLead _

theorem nat_mod_ten (l : List (Fin 10)) (h : NoTail l) (ne : l ≠ []) : nat l % 10 ≠ 0 := by
  cases hr : l.reverse with
  | nil => exact absurd (List.reverse_eq_nil_iff.1 hr) ne
  | cons d rest =>
    have hd : d ≠ 0 := h d rest hr
    have e : l = rest.reverse ++ [d] := by
      have := congrArg List.reverse hr
      simpa using this
    have : d.val ≠ 0 := fun e => hd (Fin.ext e)
    rw [e, nat_append]
    simp only [List.length_singleton, Nat.pow_one, nat, List.length_nil, Nat.pow_zero,
      Nat.mul_one, Nat.add_zero]
    omega

/-! ## The normal form keeps the number -/

def magnitude (n : Num) : Nat := nat (n.int ++ n.frac)

theorem magnitude_canon (n : Num) :
    ∃ k, magnitude n = magnitude (canon n) * 10 ^ k ∧
      n.frac.length = (canon n).frac.length + k := by
  obtain ⟨k, hk⟩ := trimRight_split n.frac
  refine ⟨k, ?_, ?_⟩
  · unfold magnitude canon
    simp only
    conv => lhs; rw [hk]
    rw [← List.append_assoc, nat_append, nat_zeros, Nat.add_zero, List.length_replicate,
      nat_append n.int, nat_append (trimLeft n.int), nat_trimLeft]
  · have := congrArg List.length hk
    simpa [canon] using this

/-! ## Equal numbers, equal forms -/

/-- A normal form. -/
structure Normal (n : Num) : Prop where
  int : NoLead n.int
  frac : NoTail n.frac
  zero : n.int = [] → n.frac = [] → n.negative = false

theorem canon_normal (n : Num) : Normal (canon n) := by
  refine ⟨trimLeft_noLead _, trimRight_noTail _, ?_⟩
  intro hi hf
  simp only [canon] at hi hf ⊢
  simp [hi, hf]

/-- With one fraction length no longer than the other, equal values force the
    lengths to be equal. -/
theorem frac_le (a b : Num) (_ha : Normal a) (hb : Normal b)
    (h : magnitude a * 10 ^ b.frac.length = magnitude b * 10 ^ a.frac.length) :
    b.frac.length ≤ a.frac.length := by
  refine Nat.le_of_not_lt fun lt => ?_
  obtain ⟨k, hk⟩ : ∃ k, b.frac.length = a.frac.length + (k + 1) :=
    ⟨b.frac.length - a.frac.length - 1, by omega⟩
  have pos : 0 < 10 ^ a.frac.length := Nat.pow_pos (by omega)
  have e : magnitude b = magnitude a * 10 ^ (k + 1) := by
    apply Nat.eq_of_mul_eq_mul_right pos
    rw [← h, hk, Nat.pow_add, Nat.mul_assoc, Nat.mul_comm (10 ^ a.frac.length)]
  have ne : b.frac ≠ [] := by
    intro c; rw [c] at lt; simp at lt
  have low := nat_mod_ten b.frac hb.frac ne
  have : magnitude b % 10 = nat b.frac % 10 := by
    have len : 0 < b.frac.length := List.length_pos_iff.2 ne
    obtain ⟨m, hm⟩ : ∃ m, b.frac.length = m + 1 := ⟨b.frac.length - 1, by omega⟩
    unfold magnitude
    rw [nat_append, hm, Nat.pow_succ, ← Nat.mul_assoc, Nat.mul_add_mod']
  rw [e, Nat.pow_succ, ← Nat.mul_assoc, Nat.mul_mod_left] at this
  exact low this.symm

theorem normal_unique (a b : Num) (ha : Normal a) (hb : Normal b) (h : Same a b) : a = b := by
  have pa : 0 < 10 ^ a.frac.length := Nat.pow_pos (by omega)
  have pb : 0 < 10 ^ b.frac.length := Nat.pow_pos (by omega)
  -- A normal form is zero only when it has no digits.
  have zero : ∀ n : Num, Normal n → magnitude n = 0 → n.int = [] ∧ n.frac = [] := by
    intro n hn hz
    unfold magnitude at hz
    rw [nat_append] at hz
    have hf : n.frac = [] := by
      refine Classical.byContradiction fun ne => ?_
      have := nat_mod_ten n.frac hn.frac ne
      have : nat n.frac = 0 := by omega
      omega
    refine ⟨?_, hf⟩
    rw [hf] at hz
    simp [nat] at hz
    exact noLead_inj n.int [] hn.int (by intro d r c; cases c) (by simpa [nat] using hz)
  -- Signs and magnitudes agree.
  have split : magnitude a * 10 ^ b.frac.length = magnitude b * 10 ^ a.frac.length ∧
      (a.negative = b.negative ∨ magnitude a = 0 ∧ magnitude b = 0) := by
    unfold Same units at h
    have cast : ∀ x y : Nat, (x : Int) * (y : Int) = ((x * y : Nat) : Int) := by
      intro x y; simp
    change (if a.negative then -(magnitude a : Int) else magnitude a) * _ =
      (if b.negative then -(magnitude b : Int) else magnitude b) * _ at h
    cases na : a.negative <;> cases nb : b.negative <;>
      simp only [na, nb, ite_true, Bool.false_eq_true, ite_false, Int.neg_mul, cast] at h
    · exact ⟨by omega, Or.inl rfl⟩
    · have l : magnitude a * 10 ^ b.frac.length = 0 := by omega
      have r : magnitude b * 10 ^ a.frac.length = 0 := by omega
      refine ⟨by omega, Or.inr ⟨?_, ?_⟩⟩
      · exact (Nat.mul_eq_zero.1 l).resolve_right (by omega)
      · exact (Nat.mul_eq_zero.1 r).resolve_right (by omega)
    · have l : magnitude a * 10 ^ b.frac.length = 0 := by omega
      have r : magnitude b * 10 ^ a.frac.length = 0 := by omega
      refine ⟨by omega, Or.inr ⟨?_, ?_⟩⟩
      · exact (Nat.mul_eq_zero.1 l).resolve_right (by omega)
      · exact (Nat.mul_eq_zero.1 r).resolve_right (by omega)
    · exact ⟨by omega, Or.inl rfl⟩
  obtain ⟨mag, sign⟩ := split
  have len : a.frac.length = b.frac.length :=
    Nat.le_antisymm (frac_le b a hb ha mag.symm) (frac_le a b ha hb mag)
  have same : magnitude a = magnitude b := by
    rw [len] at mag
    exact Nat.eq_of_mul_eq_mul_right pb mag
  have parts : nat a.int = nat b.int ∧ nat a.frac = nat b.frac := by
    unfold magnitude at same
    rw [nat_append, nat_append, len] at same
    have ha' : nat a.frac < 10 ^ b.frac.length := len ▸ nat_lt a.frac
    have hb' := nat_lt b.frac
    have q := congrArg (· / 10 ^ b.frac.length) same
    have q' : nat a.int = nat b.int := by
      simp only [head_of _ _ _ pb ha', head_of _ _ _ pb hb'] at q
      exact q
    exact ⟨q', by rw [q'] at same; omega⟩
  have hint := noLead_inj _ _ ha.int hb.int parts.1
  have hfrac := nat_inj _ _ len parts.2
  have hneg : a.negative = b.negative := by
    rcases sign with s | ⟨za, zb⟩
    · exact s
    · have x := zero a ha za
      have y := zero b hb zb
      rw [ha.zero x.1 x.2, hb.zero y.1 y.2]
  cases a; cases b
  simp_all

theorem same_canon (n : Num) : Same n (canon n) := by
  obtain ⟨k, mag, len⟩ := magnitude_canon n
  have sign : units n = units (canon n) * (10 ^ k : Nat) := by
    have flag : (canon n).negative = n.negative ∨ magnitude n = 0 := by
      by_cases z : (trimLeft n.int).isEmpty && (trimRight n.frac).isEmpty
      · right
        rw [mag]
        simp only [Bool.and_eq_true, List.isEmpty_iff] at z
        simp [magnitude, canon, z.1, z.2, nat]
      · left
        simp only [canon, Bool.not_eq_true] at z ⊢
        rw [z]; simp
    change (if n.negative then -(magnitude n : Int) else magnitude n) =
      (if (canon n).negative then -(magnitude (canon n) : Int) else magnitude (canon n)) * _
    rcases flag with f | f
    · rw [f, mag]
      cases n.negative <;> simp [Int.neg_mul]
    · have : magnitude (canon n) = 0 := by
        have p : 10 ^ k ≠ 0 := Nat.pos_iff_ne_zero.1 (Nat.pow_pos (by omega))
        rw [mag] at f
        exact (Nat.mul_eq_zero.1 f).resolve_right p
      simp [f, this]
  unfold Same
  rw [sign, len, Nat.pow_add, Int.mul_assoc]
  congr 1
  rw [Nat.mul_comm]
  simp

theorem same_symm {a b : Num} (h : Same a b) : Same b a := Eq.symm h

theorem same_trans {a b c : Num} (h : Same a b) (k : Same b c) : Same a c := by
  unfold Same at *
  have pos : ((10 ^ b.frac.length : Nat) : Int) ≠ 0 := by
    have : 0 < 10 ^ b.frac.length := Nat.pow_pos (by omega)
    omega
  apply Int.eq_of_mul_eq_mul_right pos
  calc units a * (10 ^ c.frac.length : Nat) * (10 ^ b.frac.length : Nat)
      = units a * (10 ^ b.frac.length : Nat) * (10 ^ c.frac.length : Nat) :=
        Int.mul_right_comm _ _ _
    _ = units b * (10 ^ c.frac.length : Nat) * (10 ^ a.frac.length : Nat) := by
        rw [h, Int.mul_right_comm]
    _ = units c * (10 ^ a.frac.length : Nat) * (10 ^ b.frac.length : Nat) := by
        rw [k, Int.mul_right_comm]

/-- **Same normal form exactly when the same number.** -/
theorem canon_eq_iff (a b : Num) : canon a = canon b ↔ Same a b := by
  constructor
  · intro h
    exact same_trans (same_canon a) (h ▸ same_symm (same_canon b))
  · intro h
    exact normal_unique _ _ (canon_normal a) (canon_normal b)
      (same_trans (same_symm (same_canon a)) (same_trans h (same_canon b)))

end Hoppin.Decimal
