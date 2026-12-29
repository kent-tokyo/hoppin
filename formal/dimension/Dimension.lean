/-! The periods of the versions of one natural key in a `dimension` step
(`crates/hoppin-engine/src/dimension.rs`). Times are numbers: `start` and
`fin` are the ends Hop's dimensions use. -/
namespace Hoppin.Dimension

structure Version where
  from_ : Nat
  to : Nat
  value : Nat
deriving Repr, DecidableEq

structure State where
  versions : List Version

def start : Nat := 0
def fin : Nat := 99

/-- The last version, apart from those before it. -/
def splitLast : List Version → Option (List Version × Version)
  | [] => none
  | [v] => some ([], v)
  | v :: w :: rest =>
    (splitLast (w :: rest)).map fun (before, last) => (v :: before, last)

/-- One change dated `date`; `true` when the row is rejected. -/
def step (versions : List Version) (date value : Nat) : List Version × Bool :=
  match splitLast versions with
  | none => ([⟨start, fin, value⟩], false)
  | some (before, cur) =>
    -- Loaded again: the version of that time already says this.
    if versions.any (fun v => v.from_ ≤ date ∧ date < v.to ∧ v.value = value) then
      (versions, false)
    else if cur.value = value then (versions, false)
    else if cur.from_ ≤ date ∧ date ≤ fin then
      (before ++ [{ cur with to := date }, ⟨date, fin, value⟩], false)
    else (versions, true)

/-- Each version ends where the next begins, none ends before it starts, and
    the last one is open. -/
def Chain : List Version → Prop
  | [] => True
  | [v] => v.from_ ≤ v.to ∧ v.to = fin
  | v :: w :: rest => v.from_ ≤ v.to ∧ v.to = w.from_ ∧ Chain (w :: rest)

theorem splitLast_eq : ∀ (l before : List Version) (last : Version),
    splitLast l = some (before, last) → l = before ++ [last]
  | [], _, _, h => by simp [splitLast] at h
  | [v], before, last, h => by
    simp [splitLast] at h
    obtain ⟨rfl, rfl⟩ := h
    rfl
  | v :: w :: rest, before, last, h => by
    simp only [splitLast, Option.map_eq_some_iff] at h
    obtain ⟨⟨b, l'⟩, hs, he⟩ := h
    simp at he
    obtain ⟨rfl, rfl⟩ := he
    rw [splitLast_eq (w :: rest) b l' hs]
    rfl

/-- Closing the last version at `date` and opening the next keeps the chain. -/
theorem chain_close : ∀ (before : List Version) (cur : Version) (date value : Nat),
    Chain (before ++ [cur]) → cur.from_ ≤ date → date ≤ fin →
    Chain (before ++ [{ cur with to := date }, ⟨date, fin, value⟩])
  | [], cur, date, value, _, h₁, h₂ => by
    simp [Chain, h₁, h₂]
  | [v], cur, date, value, h, h₁, h₂ => by
    simp only [List.cons_append, List.nil_append, Chain] at h ⊢
    exact ⟨h.1, h.2.1, h₁, trivial, h₂, trivial⟩
  | v :: w :: rest, cur, date, value, h, h₁, h₂ => by
    have ih := chain_close (w :: rest) cur date value
    simp only [List.cons_append, Chain] at h ⊢
    exact ⟨h.1, h.2.1, ih (by simpa using h.2.2) h₁ h₂⟩

theorem step_chain (versions : List Version) (date value : Nat) (h : Chain versions) :
    Chain (step versions date value).1 := by
  unfold step
  cases hs : splitLast versions with
  | none => simp [Chain, start, fin]
  | some p =>
    obtain ⟨before, cur⟩ := p
    have e := splitLast_eq _ _ _ hs
    simp only
    split
    · exact h
    · split
      · exact h
      · split
        · rename_i ok
          exact chain_close before cur date value (e ▸ h) ok.1 ok.2
        · exact h

/-- The versions after a list of changes `(date, value)`. -/
def run (changes : List (Nat × Nat)) : List Version :=
  changes.foldl (fun v c => (step v c.1 c.2).1) []

/-- Which changes are rejected. -/
def rejected : List Version → List (Nat × Nat) → List Bool
  | _, [] => []
  | v, c :: rest => (step v c.1 c.2).2 :: rejected (step v c.1 c.2).1 rest

/-- **Whatever dates the changes carry, the history stays a chain.** -/
theorem run_chain (changes : List (Nat × Nat)) : Chain (run changes) := by
  unfold run
  suffices ∀ v, Chain v → Chain (changes.foldl (fun v c => (step v c.1 c.2).1) v) from
    this [] trivial
  induction changes with
  | nil => intro v h; exact h
  | cons c rest ih => intro v h; exact ih _ (step_chain v c.1 c.2 h)

theorem chain_after : ∀ (v : Version) (rest : List Version), Chain (v :: rest) →
    v.from_ ≤ v.to ∧ ∀ w ∈ rest, v.to ≤ w.from_
  | v, [], h => ⟨h.1, by simp⟩
  | v, w :: rest, h => by
    have ih := chain_after w rest h.2.2
    refine ⟨h.1, fun x hx => ?_⟩
    rcases List.mem_cons.1 hx with rfl | hx
    · exact Nat.le_of_eq h.2.1
    · have := ih.2 x hx
      have := h.2.1
      omega

theorem chain_pairwise : ∀ l : List Version, Chain l → l.Pairwise (fun a b => a.to ≤ b.from_)
  | [], _ => List.Pairwise.nil
  | [_], _ => List.pairwise_singleton _ _
  | v :: w :: rest, h =>
    List.Pairwise.cons (chain_after v (w :: rest) h).2 (chain_pairwise (w :: rest) h.2.2)

/-- **No two versions of a key cover the same moment.** -/
theorem no_overlap (changes : List (Nat × Nat)) :
    (run changes).Pairwise (fun a b => a.to ≤ b.from_) :=
  chain_pairwise _ (run_chain changes)

end Hoppin.Dimension
