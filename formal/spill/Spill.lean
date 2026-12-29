/-! Grouping that spills to disk (`crates/hoppin-engine/src/blocking/group_by.rs`
and `Merge` in `spill.rs`): each run keeps a partial result per group, the runs
are merged by key and the parts of one group are combined. -/
namespace Hoppin.Spill

/-- What the aggregates of one group keep. `none` values are NULL. -/
structure Summary where
  rows : Nat
  values : List Int
deriving Repr, DecidableEq

def one (v : Option Int) : Summary := ⟨1, v.toList⟩

def Summary.empty : Summary := ⟨0, []⟩

/-- `State::merge`: the earlier part first. -/
def Summary.add (a b : Summary) : Summary := ⟨a.rows + b.rows, a.values ++ b.values⟩

def summary (vs : List (Option Int)) : Summary :=
  vs.foldl (fun s v => s.add (one v)) .empty

/-! The aggregates, read from the summary. -/

def count (s : Summary) : Nat := s.rows
def sum (s : Summary) : Option Int := if s.values.isEmpty then none else some s.values.sum
def min (s : Summary) : Option Int := s.values.min?
def max (s : Summary) : Option Int := s.values.max?
def first (s : Summary) : Option Int := s.values.head?
def last (s : Summary) : Option Int := s.values.getLast?

theorem add_assoc (a b c : Summary) : (a.add b).add c = a.add (b.add c) := by
  simp [Summary.add, Nat.add_assoc]

theorem add_empty (a : Summary) : a.add .empty = a := by simp [Summary.add, Summary.empty]

theorem empty_add (a : Summary) : Summary.empty.add a = a := by simp [Summary.add, Summary.empty]

theorem fold_add (s : Summary) (vs : List (Option Int)) :
    vs.foldl (fun s v => s.add (one v)) s = s.add (summary vs) := by
  unfold summary
  induction vs generalizing s with
  | nil => simp [add_empty]
  | cons v rest ih =>
    simp only [List.foldl_cons]
    rw [ih, ih (Summary.empty.add (one v)), empty_add, add_assoc]

theorem summary_append (a b : List (Option Int)) :
    summary (a ++ b) = (summary a).add (summary b) := by
  conv => lhs; unfold summary
  rw [List.foldl_append, fold_add]
  rfl

/-- Parts of one group, combined in order. -/
def combine (parts : List Summary) : Summary := parts.foldl Summary.add .empty

theorem combine_fold (s : Summary) (parts : List Summary) :
    parts.foldl Summary.add s = s.add (combine parts) := by
  unfold combine
  induction parts generalizing s with
  | nil => simp [add_empty]
  | cons p rest ih =>
    simp only [List.foldl_cons]
    rw [ih, ih (Summary.empty.add p), empty_add, add_assoc]

/-- **However the rows of a group are cut into parts, combining the parts
    gives the result of all of them.** -/
theorem combine_parts (chunks : List (List (Option Int))) :
    combine (chunks.map summary) = summary chunks.flatten := by
  induction chunks with
  | nil => rfl
  | cons c rest ih =>
    simp only [List.map_cons, List.flatten_cons]
    rw [summary_append, ← ih]
    conv => lhs; unfold combine
    rw [List.foldl_cons, combine_fold, empty_add]

/-! ## The merge of runs -/

/-- One row of a run: the group's key and its part. -/
abbrev Entry := Nat × Summary

def le (a b : Entry) : Bool := decide (a.1 ≤ b.1)

def Sorted (l : List Entry) : Prop := l.Pairwise (fun a b => a.1 ≤ b.1)

def of (k : Nat) (l : List Entry) : List Entry := l.filter (fun e => e.1 == k)

/-- `Merge`: the smallest head, the earlier run among equals. -/
def merge2 : List Entry → List Entry → List Entry
  | [], b => b
  | a, [] => a
  | x :: xs, y :: ys =>
    if x.1 ≤ y.1 then x :: merge2 xs (y :: ys) else y :: merge2 (x :: xs) ys

theorem mem_merge2 (a b : List Entry) (e : Entry) : e ∈ merge2 a b ↔ e ∈ a ∨ e ∈ b := by
  fun_induction merge2 a b with
  | case1 b => simp
  | case2 a => simp
  | case3 x xs y ys h ih => simp only [List.mem_cons, ih, or_assoc]
  | case4 x xs y ys h ih =>
    rw [List.mem_cons, ih, List.mem_cons (b := y) (l := ys)]
    constructor
    · rintro (h | h | h)
      · exact Or.inr (Or.inl h)
      · exact Or.inl h
      · exact Or.inr (Or.inr h)
    · rintro (h | h | h)
      · exact Or.inr (Or.inl h)
      · exact Or.inl h
      · exact Or.inr (Or.inr h)

/-- The merge of sorted runs is sorted, so equal keys are neighbours. -/
theorem merge2_sorted (a b : List Entry) (ha : Sorted a) (hb : Sorted b) :
    Sorted (merge2 a b) := by
  unfold Sorted at *
  fun_induction merge2 a b with
  | case1 b => exact hb
  | case2 a => exact ha
  | case3 x xs y ys h ih =>
    refine List.pairwise_cons.2 ⟨?_, ih (List.pairwise_cons.1 ha).2 hb⟩
    intro e he
    rcases (mem_merge2 _ _ _).1 he with he | he
    · exact (List.pairwise_cons.1 ha).1 e he
    · rcases List.mem_cons.1 he with rfl | he
      · exact h
      · exact Nat.le_trans h ((List.pairwise_cons.1 hb).1 e he)
  | case4 x xs y ys h ih =>
    refine List.pairwise_cons.2 ⟨?_, ih ha (List.pairwise_cons.1 hb).2⟩
    have h' : y.1 ≤ x.1 := by omega
    intro e he
    rcases (mem_merge2 _ _ _).1 he with he | he
    · rcases List.mem_cons.1 he with rfl | he
      · exact h'
      · exact Nat.le_trans h' ((List.pairwise_cons.1 ha).1 e he)
    · exact (List.pairwise_cons.1 hb).1 e he

/-- Among one key, the merge keeps the order of the runs. -/
theorem merge2_stable (k : Nat) (a b : List Entry) (ha : Sorted a) :
    of k (merge2 a b) = of k a ++ of k b := by
  unfold Sorted at ha
  fun_induction merge2 a b with
  | case1 b => simp [of]
  | case2 a => simp [of]
  | case3 x xs y ys h ih =>
    have := ih (List.pairwise_cons.1 ha).2
    unfold of at *
    by_cases hx : x.1 == k
    · rw [List.filter_cons_of_pos (p := fun e : Entry => e.1 == k) hx, this,
        List.filter_cons_of_pos (p := fun e : Entry => e.1 == k) hx, List.cons_append]
    · rw [List.filter_cons_of_neg (p := fun e : Entry => e.1 == k) hx, this,
        List.filter_cons_of_neg (p := fun e : Entry => e.1 == k) hx]
  | case4 x xs y ys h ih =>
    have := ih ha
    unfold of at *
    by_cases hy : y.1 == k
    · have none : (x :: xs).filter (fun e : Entry => e.1 == k) = [] := by
        rw [List.filter_eq_nil_iff]
        intro e he
        have yk : y.1 = k := by simpa using hy
        have : x.1 ≤ e.1 := by
          rcases List.mem_cons.1 he with rfl | he
          · exact Nat.le_refl _
          · exact (List.pairwise_cons.1 ha).1 e he
        simp; omega
      rw [List.filter_cons_of_pos (p := fun e : Entry => e.1 == k) hy, this, none,
        List.filter_cons_of_pos (p := fun e : Entry => e.1 == k) hy, List.nil_append,
        List.nil_append]
    · rw [List.filter_cons_of_neg (p := fun e : Entry => e.1 == k) hy, this,
        List.filter_cons_of_neg (p := fun e : Entry => e.1 == k) hy]

def mergeAll (runs : List (List Entry)) : List Entry := runs.foldl merge2 []

theorem mergeAll_stable (k : Nat) (runs : List (List Entry)) (h : ∀ r ∈ runs, Sorted r) :
    Sorted (mergeAll runs) ∧ of k (mergeAll runs) = (runs.map (of k)).flatten := by
  unfold mergeAll
  suffices ∀ acc, Sorted acc → Sorted (runs.foldl merge2 acc) ∧
      of k (runs.foldl merge2 acc) = of k acc ++ (runs.map (of k)).flatten by
    simpa [of] using this [] List.Pairwise.nil
  induction runs with
  | nil => intro acc ha; simp [ha]
  | cons r rest ih =>
    intro acc ha
    have hr := h r (by simp)
    have := ih (fun x hx => h x (by simp [hx])) (merge2 acc r) (merge2_sorted _ _ ha hr)
    refine ⟨this.1, ?_⟩
    rw [List.foldl_cons, this.2, merge2_stable k acc r ha]
    simp

/-- A run holds one entry per key, made of the run's own rows. -/
def Holds (run : List Entry) (rows : Nat → List (Option Int)) : Prop :=
  Sorted run ∧ ∀ k, combine ((of k run).map Prod.snd) = summary (rows k)

/-- **The group read off the merged runs is the group of all rows**, in the
    order the runs were written. -/
theorem spilled_equals_memory (k : Nat)
    (runs : List (List Entry × (Nat → List (Option Int))))
    (h : ∀ r ∈ runs, Holds r.1 r.2) :
    combine ((of k (mergeAll (runs.map Prod.fst))).map Prod.snd)
      = summary (runs.map (fun r => r.2 k)).flatten := by
  have sorted : ∀ r ∈ runs.map Prod.fst, Sorted r := by
    intro r hr
    obtain ⟨x, hx, rfl⟩ := List.mem_map.1 hr
    exact (h x hx).1
  rw [(mergeAll_stable k _ sorted).2]
  clear sorted
  induction runs with
  | nil => rfl
  | cons r rest ih =>
    have hr := (h r (by simp)).2 k
    have ih := ih (fun x hx => h x (by simp [hx]))
    simp only [List.map_cons, List.flatten_cons, List.map_append]
    rw [summary_append, ← ih, ← hr]
    conv => lhs; unfold combine
    rw [List.foldl_append, combine_fold]
    rfl

end Hoppin.Spill
