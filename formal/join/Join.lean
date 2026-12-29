/-! Joining two inputs sorted by key
(`Join` in `crates/hoppin-engine/src/join/merge.rs`). -/

namespace Hoppin.Join

/-- A row: its key and its place in its input. -/
abbrev Row := Nat × Nat

abbrev Out := List (Option Nat × Option Nat)

def keys (l : List Row) : List Nat := l.map (·.1)

/-- Stable sort by key. -/
def insert (x : Row) : List Row → List Row
  | [] => [x]
  | y :: ys => if x.1 ≤ y.1 then x :: y :: ys else y :: insert x ys

def sort (l : List Row) : List Row := l.foldr insert []

/-- The smallest key at the head of either side. -/
def next : List Row → List Row → Option Nat
  | [], [] => none
  | a :: _, [] => some a.1
  | [], b :: _ => some b.1
  | a :: _, b :: _ => some (min a.1 b.1)

/-- The rows of one key from both sides. -/
def group (keepLeft keepRight : Bool) (l r : List Row) : Out :=
  if r = [] then
    if keepLeft then l.map fun a => (some a.2, none) else []
  else if l = [] then
    if keepRight then r.map fun b => (none, some b.2) else []
  else l.flatMap fun a => r.map fun b => (some a.2, some b.2)

/-- One key group at a time, as the engine does. `fuel` bounds the steps. -/
def merge (kl kr : Bool) : Nat → List Row → List Row → Out
  | 0, _, _ => []
  | fuel + 1, l, r =>
    match next l r with
    | none => []
    | some k =>
      group kl kr (l.takeWhile (·.1 = k)) (r.takeWhile (·.1 = k))
        ++ merge kl kr fuel (l.dropWhile (·.1 = k)) (r.dropWhile (·.1 = k))

def join (kl kr : Bool) (l r : List Row) : Out :=
  merge kl kr (l.length + r.length) (sort l) (sort r)

/-! ## How many rows come out -/

/-- Pairs by definition: every left row with every right row of its key. -/
def pairs (l r : List Row) : Nat := (l.map fun a => (keys r).count a.1).sum

def lonely (l r : List Row) : Nat := (l.filter fun a => (keys r).count a.1 = 0).length

/-- The count each join type must have. -/
def expected (kl kr : Bool) (l r : List Row) : Nat :=
  pairs l r + (if kl then lonely l r else 0) + (if kr then lonely r l else 0)

abbrev Sorted (l : List Row) : Prop := l.Pairwise fun a b => a.1 ≤ b.1

/-- A sorted input splits into the rows of its smallest key and larger ones. -/
theorem split (k : Nat) :
    ∀ l : List Row, Sorted l → (∀ a ∈ l, k ≤ a.1) →
      (∀ a ∈ l.takeWhile (·.1 = k), a.1 = k) ∧ (∀ a ∈ l.dropWhile (·.1 = k), k < a.1) := by
  intro l
  induction l with
  | nil => simp
  | cons x xs ih =>
    intro hs hk
    have hs' := List.pairwise_cons.mp hs
    have ih := ih hs'.2 (fun a ha => hk a (by simp [ha]))
    by_cases h : x.1 = k
    · simp only [List.takeWhile_cons, List.dropWhile_cons, decide_eq_true h, if_true]
      refine ⟨?_, ih.2⟩
      intro a ha
      cases List.mem_cons.mp ha with
      | inl e => rw [e]; exact h
      | inr e => exact ih.1 a e
    · simp only [List.takeWhile_cons, List.dropWhile_cons, decide_eq_false h]
      refine ⟨by simp, ?_⟩
      have hx : k < x.1 := Nat.lt_of_le_of_ne (hk x (by simp)) (Ne.symm h)
      intro a ha
      cases List.mem_cons.mp ha with
      | inl e => rw [e]; exact hx
      | inr e => exact Nat.lt_of_lt_of_le hx (hs'.1 a e)

theorem count_key_eq (k : Nat) (g : List Row) (h : ∀ a ∈ g, a.1 = k) :
    (keys g).count k = g.length := by
  induction g with
  | nil => simp [keys]
  | cons x xs ih =>
    have hx := h x (by simp)
    have := ih (fun a ha => h a (by simp [ha]))
    simp only [keys, List.map_cons, List.count_cons, hx, beq_self_eq_true, if_true,
      List.length_cons]
    unfold keys at this
    omega

theorem count_key_ne (k : Nat) (g : List Row) (h : ∀ a ∈ g, a.1 ≠ k) :
    (keys g).count k = 0 := by
  apply List.count_eq_zero.mpr
  intro hm
  obtain ⟨a, ha, e⟩ := List.mem_map.mp hm
  exact h a ha e

theorem map_sum_const (g : List Row) (f : Row → Nat) (n : Nat) (h : ∀ a ∈ g, f a = n) :
    (g.map f).sum = g.length * n := by
  induction g with
  | nil => simp
  | cons x xs ih =>
    simp only [List.map_cons, List.sum_cons, List.length_cons, h x (by simp),
      ih (fun a ha => h a (by simp [ha])), Nat.add_mul, Nat.one_mul]
    omega

section
variable (k : Nat) (g d g' d' : List Row)
  (hg : ∀ a ∈ g, a.1 = k) (hd : ∀ a ∈ d, k < a.1)
  (hg' : ∀ a ∈ g', a.1 = k) (hd' : ∀ a ∈ d', k < a.1)
include hg hd hg' hd'

theorem pairs_split : pairs (g ++ d) (g' ++ d') = g.length * g'.length + pairs d d' := by
  have c (n : Nat) : (keys (g' ++ d')).count n = (keys g').count n + (keys d').count n := by
    simp [keys, List.count_append]
  unfold pairs
  simp only [c, List.map_append, List.sum_append]
  congr 1
  · apply map_sum_const
    intro a ha
    rw [hg a ha, count_key_eq k g' hg',
      count_key_ne k d' (fun b hb => Nat.ne_of_gt (hd' b hb))]
    omega
  · congr 1
    apply List.map_congr_left
    intro a ha
    rw [count_key_ne a.1 g' (fun b hb => by
      have h1 := hg' b hb
      have h2 := hd a ha
      omega)]
    omega

theorem lonely_split :
    lonely (g ++ d) (g' ++ d') = (if g' = [] then g.length else 0) + lonely d d' := by
  have c (n : Nat) : (keys (g' ++ d')).count n = (keys g').count n + (keys d').count n := by
    simp [keys, List.count_append]
  unfold lonely
  simp only [c, List.filter_append, List.length_append]
  congr 1
  · have z : (keys d').count k = 0 :=
      count_key_ne k d' (fun b hb => Nat.ne_of_gt (hd' b hb))
    split
    · rename_i e
      rw [List.filter_eq_self.mpr]
      intro a ha
      rw [hg a ha, z, e]
      simp [keys]
    · rename_i e
      rw [List.filter_eq_nil_iff.mpr]
      · rfl
      intro a ha
      rw [hg a ha, z, count_key_eq k g' hg']
      simp [e]
  · congr 1
    apply List.filter_congr
    intro a ha
    rw [count_key_ne a.1 g' (fun b hb => by
      have h1 := hg' b hb
      have h2 := hd a ha
      omega)]
    simp

end

theorem group_length (kl kr : Bool) (l r : List Row) :
    (group kl kr l r).length =
      l.length * r.length + (if kl then (if r = [] then l.length else 0) else 0)
        + (if kr then (if l = [] then r.length else 0) else 0) := by
  unfold group
  by_cases hr : r = []
  · by_cases hl : l = []
    · simp [hr, hl]
    · cases kl <;> simp [hr, hl]
  · by_cases hl : l = []
    · cases kr <;> simp [hr, hl]
    · simp only [hr, hl, if_false]
      have : (l.flatMap fun a => r.map fun b => ((some a.2 : Option Nat), (some b.2 : Option Nat))).length
          = l.length * r.length := by
        rw [List.length_flatMap, map_sum_const l _ r.length (by simp)]
      simp [this]

theorem next_spec (k : Nat) (l r : List Row) (hl : Sorted l) (hr : Sorted r)
    (h : next l r = some k) :
    (∀ a ∈ l, k ≤ a.1) ∧ (∀ b ∈ r, k ≤ b.1) ∧
      ((∃ a ∈ l.head?, a.1 = k) ∨ (∃ b ∈ r.head?, b.1 = k)) := by
  have head (x : Row) (xs : List Row) (s : Sorted (x :: xs)) (n : Nat) (hn : n ≤ x.1) :
      ∀ a ∈ x :: xs, n ≤ a.1 := by
    intro a ha
    cases List.mem_cons.mp ha with
    | inl e => rw [e]; exact hn
    | inr e => exact Nat.le_trans hn ((List.pairwise_cons.mp s).1 a e)
  match l, r, h with
  | a :: as, [], h =>
    simp only [next, Option.some.injEq] at h
    exact ⟨head a as hl k (by omega), by simp, Or.inl (by simp [h])⟩
  | [], b :: bs, h =>
    simp only [next, Option.some.injEq] at h
    exact ⟨by simp, head b bs hr k (by omega), Or.inr (by simp [h])⟩
  | a :: as, b :: bs, h =>
    simp only [next, Option.some.injEq] at h
    refine ⟨head a as hl k (by omega), head b bs hr k (by omega), ?_⟩
    by_cases hab : a.1 ≤ b.1
    · exact Or.inl (by simp; omega)
    · exact Or.inr (by simp; omega)

theorem drop_shorter (k : Nat) (l : List Row) :
    (l.dropWhile (·.1 = k)).length ≤ l.length :=
  (List.dropWhile_sublist _).length_le

theorem merge_length (kl kr : Bool) :
    ∀ (fuel : Nat) (l r : List Row), Sorted l → Sorted r → l.length + r.length ≤ fuel →
      (merge kl kr fuel l r).length = expected kl kr l r := by
  intro fuel
  induction fuel with
  | zero =>
    intro l r _ _ h
    have hl : l = [] := List.eq_nil_of_length_eq_zero (by omega)
    have hr : r = [] := List.eq_nil_of_length_eq_zero (by omega)
    subst hl; subst hr
    simp [merge, expected, pairs, lonely]
  | succ fuel ih =>
    intro l r hl hr hlen
    unfold merge
    cases hn : next l r with
    | none =>
      have : l = [] ∧ r = [] := by
        cases l <;> cases r <;> simp [next] at hn ⊢
      obtain ⟨rfl, rfl⟩ := this
      simp [expected, pairs, lonely]
    | some k =>
      obtain ⟨hkl, hkr, hhead⟩ := next_spec k l r hl hr hn
      have sl := split k l hl hkl
      have sr := split k r hr hkr
      have shorter : (l.dropWhile (·.1 = k)).length + (r.dropWhile (·.1 = k)).length
          < l.length + r.length := by
        have dl := drop_shorter k l
        have dr := drop_shorter k r
        rcases hhead with ⟨a, ha, e⟩ | ⟨b, hb, e⟩
        · cases l with
          | nil => simp at ha
          | cons x xs =>
            have hx : x.1 = k := by simp at ha; rw [ha]; exact e
            have := drop_shorter k xs
            simp only [List.dropWhile_cons, decide_eq_true hx, if_true, List.length_cons] at *
            omega
        · cases r with
          | nil => simp at hb
          | cons x xs =>
            have hx : x.1 = k := by simp at hb; rw [hb]; exact e
            have := drop_shorter k xs
            simp only [List.dropWhile_cons, decide_eq_true hx, if_true, List.length_cons] at *
            omega
      have rec_ := ih (l.dropWhile (·.1 = k)) (r.dropWhile (·.1 = k))
        (hl.sublist (List.dropWhile_sublist _)) (hr.sublist (List.dropWhile_sublist _))
        (by omega)
      have L : l = l.takeWhile (·.1 = k) ++ l.dropWhile (·.1 = k) :=
        (List.takeWhile_append_dropWhile).symm
      have R : r = r.takeWhile (·.1 = k) ++ r.dropWhile (·.1 = k) :=
        (List.takeWhile_append_dropWhile).symm
      have e : expected kl kr l r = (group kl kr (l.takeWhile (·.1 = k))
          (r.takeWhile (·.1 = k))).length
          + expected kl kr (l.dropWhile (·.1 = k)) (r.dropWhile (·.1 = k)) := by
        conv => lhs; rw [L, R]
        unfold expected
        rw [pairs_split k _ _ _ _ sl.1 sl.2 sr.1 sr.2,
          lonely_split k _ _ _ _ sl.1 sl.2 sr.1 sr.2,
          lonely_split k _ _ _ _ sr.1 sr.2 sl.1 sl.2, group_length]
        cases kl <;> cases kr <;>
          simp only [Bool.false_eq_true, if_false, if_true] <;> omega
      rw [List.length_append, rec_, e]

theorem insert_perm (x : Row) (l : List Row) : (insert x l).Perm (x :: l) := by
  induction l with
  | nil => exact .refl _
  | cons y ys ih =>
    unfold insert
    split
    · exact .refl _
    · exact (ih.cons y).trans (.swap x y ys)

theorem sort_perm (l : List Row) : (sort l).Perm l := by
  induction l with
  | nil => exact .refl _
  | cons x xs ih => exact (insert_perm x _).trans (ih.cons x)

theorem insert_sorted (x : Row) (l : List Row) (h : Sorted l) : Sorted (insert x l) := by
  induction l with
  | nil => simp [insert]
  | cons y ys ih =>
    have hs := List.pairwise_cons.mp h
    unfold insert
    split
    · rename_i hxy
      refine List.pairwise_cons.mpr ⟨?_, h⟩
      intro a ha
      cases List.mem_cons.mp ha with
      | inl e => rw [e]; exact hxy
      | inr e => exact Nat.le_trans hxy (hs.1 a e)
    · rename_i hxy
      refine List.pairwise_cons.mpr ⟨?_, ih hs.2⟩
      intro a ha
      cases List.mem_cons.mp ((insert_perm x ys).mem_iff.mp ha) with
      | inl e => rw [e]; omega
      | inr e => exact hs.1 a e

theorem sort_sorted (l : List Row) : Sorted (sort l) := by
  induction l with
  | nil => simp [sort]
  | cons x xs ih => exact insert_sorted x _ ih

theorem expected_perm (kl kr : Bool) (l l' r r' : List Row)
    (hl : l.Perm l') (hr : r.Perm r') : expected kl kr l r = expected kl kr l' r' := by
  have kr_ : ∀ n, (keys r).count n = (keys r').count n := fun n => (hr.map _).count_eq n
  have kl_ : ∀ n, (keys l).count n = (keys l').count n := fun n => (hl.map _).count_eq n
  have p : pairs l r = pairs l' r' := by
    unfold pairs
    simp only [kr_]
    exact (hl.map _).sum_nat
  have a : lonely l r = lonely l' r' := by
    unfold lonely
    simp only [kr_]
    exact (hl.filter _).length_eq
  have b : lonely r l = lonely r' l' := by
    unfold lonely
    simp only [kl_]
    exact (hr.filter _).length_eq
  unfold expected
  rw [p, a, b]

/-- Every join type gives as many rows as its definition, whatever order
the inputs arrive in: no pair is lost or made twice. -/
theorem join_count (kl kr : Bool) (l r : List Row) :
    (join kl kr l r).length = expected kl kr l r := by
  unfold join
  rw [merge_length kl kr _ _ _ (sort_sorted l) (sort_sorted r)
    (by rw [(sort_perm l).length_eq, (sort_perm r).length_eq]; omega)]
  exact expected_perm kl kr _ _ _ _ (sort_perm l) (sort_perm r)

end Hoppin.Join
