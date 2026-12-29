/-! The text by which rows are grouped, joined, looked up and deduplicated
(`key_text` in `crates/hoppin-engine/src/blocking/sort.rs`) tells apart every
two lists of values. -/
namespace Hoppin.Keys

/-- Between two values. -/
def sep : Char := '\x1f'

/-- One value: the letter of its type and its text. -/
structure Item where
  tag : Char
  body : List Char
  tag_ne : tag ≠ sep

/-- A separator inside a text is doubled. -/
def escape : List Char → List Char
  | [] => []
  | c :: rest => if c = sep then sep :: sep :: escape rest else c :: escape rest

def encode : List Item → List Char
  | [] => []
  | v :: rest => v.tag :: (escape v.body ++ sep :: encode rest)

/-- What follows a value never starts with the separator. -/
def Clean (s : List Char) : Prop := ∀ c rest, s = c :: rest → c ≠ sep

theorem clean_encode (values : List Item) : Clean (encode values) := by
  intro c rest h
  cases values with
  | nil => simp [encode] at h
  | cons v vs =>
    simp only [encode, List.cons.injEq] at h
    exact h.1 ▸ v.tag_ne

/-- The end of a value can be found, so both it and what follows are fixed. -/
theorem split_escape : ∀ (a b x y : List Char), Clean x → Clean y →
    escape a ++ sep :: x = escape b ++ sep :: y → a = b ∧ x = y
  | [], [], x, y, _, _, h => by simpa [escape] using h
  | [], d :: ds, x, y, hx, _, h => by
    by_cases hd : d = sep
    · simp [escape, hd] at h
      exact absurd rfl (hx _ _ h)
    · simp [escape, hd] at h
      exact absurd h.1.symm hd
  | c :: cs, [], x, y, _, hy, h => by
    by_cases hc : c = sep
    · simp only [escape, hc, ite_true, List.cons_append, List.nil_append, List.cons.injEq,
        true_and] at h
      exact absurd rfl (hy _ _ h.symm)
    · simp only [escape, hc, ite_false, List.cons_append, List.nil_append, List.cons.injEq] at h
      exact h.1.elim
  | c :: cs, d :: ds, x, y, hx, hy, h => by
    by_cases hc : c = sep <;> by_cases hd : d = sep <;>
      simp only [escape, hc, hd, ite_true, ite_false, List.cons_append, List.cons.injEq,
        true_and] at h
    · have := split_escape cs ds x y hx hy h
      exact ⟨by rw [hc, hd, this.1], this.2⟩
    · exact absurd h.1.symm hd
    · exact h.1.elim
    · have := split_escape cs ds x y hx hy h.2
      exact ⟨by rw [h.1, this.1], this.2⟩

/-- **Different values never make the same key.** -/
theorem encode_injective : ∀ a b : List Item, encode a = encode b →
    a.map (fun v => (v.tag, v.body)) = b.map (fun v => (v.tag, v.body))
  | [], [], _ => rfl
  | [], _ :: _, h => by simp [encode] at h
  | _ :: _, [], h => by simp [encode] at h
  | v :: vs, w :: ws, h => by
    simp only [encode, List.cons.injEq] at h
    have := split_escape v.body w.body _ _ (clean_encode vs) (clean_encode ws) h.2
    simp [h.1, this.1, encode_injective vs ws this.2]

end Hoppin.Keys
