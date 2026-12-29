/-! An upsert by key (`plan_merge` in
`crates/hoppin-core/src/sql/plan/merge.rs`): matching rows are updated,
then rows with no match are inserted. An empty key matches nothing. -/

namespace Hoppin.Upsert

/-- A key (`none` when empty) and a value. -/
abbrev Row := Option Nat × Nat

def matches_ (a b : Row) : Bool := a.1.isSome && a.1 = b.1

def update (input : List Row) (t : Row) : Row :=
  match input.find? (matches_ t) with
  | some s => (t.1, s.2)
  | none => t

def upsert (table input : List Row) : List Row :=
  table.map (update input) ++ input.filter fun s => !table.any fun t => matches_ t s

/-- Every key is there, and only once. -/
def Keyed (input : List Row) : Prop :=
  (∀ s ∈ input, s.1.isSome) ∧ input.Pairwise fun a b => a.1 ≠ b.1

theorem find_key (input : List Row) (h : Keyed input) (s t : Row) (hs : s ∈ input)
    (e : matches_ t s = true) : input.find? (matches_ t) = some s := by
  obtain ⟨hk, hu⟩ := h
  induction input with
  | nil => simp at hs
  | cons x xs ih =>
    have hu' := List.pairwise_cons.mp hu
    cases List.mem_cons.mp hs with
    | inl h => subst h; simp [e]
    | inr h =>
      have : matches_ t x = false := by
        have h1 := hu'.1 s h
        simp only [matches_, Bool.and_eq_true, decide_eq_true_eq] at e ⊢
        simp only [Bool.and_eq_false_iff, decide_eq_false_iff_not]
        exact Or.inr (fun c => h1 (c.symm.trans e.2))
      rw [List.find?_cons, this]
      exact ih h (fun a ha => hk a (by simp [ha])) hu'.2

theorem update_key (input : List Row) (t : Row) : (update input t).1 = t.1 := by
  unfold update; split <;> rfl

theorem update_twice (input : List Row) (t : Row) :
    update input (update input t) = update input t := by
  unfold update
  cases h : input.find? (matches_ t) with
  | none => simp [h]
  | some s =>
    have : matches_ (t.1, s.2) = matches_ t := rfl
    simp [this, h]

/-- Running the same upsert again changes nothing, when every input key is
filled in and appears once. -/
theorem upsert_again (table input : List Row) (h : Keyed input) :
    upsert (upsert table input) input = upsert table input := by
  have all : (input.filter fun s => !(upsert table input).any fun t => matches_ t s) = [] := by
    rw [List.filter_eq_nil_iff]
    intro s hs
    have hk := h.1 s hs
    simp only [Bool.not_eq_true', Bool.not_eq_false, List.any_eq_true]
    by_cases hm : ∃ t ∈ table, matches_ t s = true
    · obtain ⟨t, ht, e⟩ := hm
      refine ⟨update input t, List.mem_append_left _ (List.mem_map_of_mem ht), ?_⟩
      simpa [matches_, update_key] using e
    · refine ⟨s, List.mem_append_right _ (List.mem_filter.mpr ⟨hs, ?_⟩), ?_⟩
      · simpa using fun a b hab => by
          have := fun c => hm ⟨(a, b), hab, c⟩
          simpa using this
      · simp [matches_, hk]
  have same : (upsert table input).map (update input) = upsert table input := by
    unfold upsert
    rw [List.map_append, List.map_map]
    congr 1
    · apply List.map_congr_left
      intro t _
      exact update_twice input t
    · rw [List.map_congr_left (g := id), List.map_id]
      intro s hs
      have hs := (List.mem_filter.mp hs).1
      have m : matches_ s s = true := by simp [matches_, h.1 s hs]
      simp [update, find_key input h s s hs m]
  show (upsert table input).map (update input) ++ _ = _
  rw [same, all, List.append_nil]

/-- With an empty key the second run adds the row again. -/
theorem empty_key_adds_again :
    upsert (upsert [] [(none, 1)]) [(none, 1)] = [(none, 1), (none, 1)] := by decide

end Hoppin.Upsert
