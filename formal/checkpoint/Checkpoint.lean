/-! What an incremental load reads next, and which row it remembers.

Model of `crates/hoppin-engine/src/checkpoint.rs`. Values are integers: the
argument only uses that they are totally ordered. A key value may be NULL
(`none`), which comes before every value. -/
namespace Hoppin.Checkpoint

abbrev Key := List (Option Int)

/-- A row, as far as the checkpoint looks at it: the incremental column and
    the key columns. -/
structure Row where
  value : Option Int
  key : Key
deriving Repr, DecidableEq

/-- A saved mark: the column value (never NULL) and the key. -/
structure Mark where
  value : Int
  key : Key
deriving Repr, DecidableEq

/-! ## The order Hoppin picks the last row by -/

def compareOpt : Option Int → Option Int → Ordering
  | none, none => .eq
  | none, some _ => .lt
  | some _, none => .gt
  | some x, some y => if x < y then .lt else if x = y then .eq else .gt

/-- `compare_keys`. -/
def compareKeys : Key → Key → Ordering
  | x :: xs, y :: ys =>
    match compareOpt x y with
    | .eq => compareKeys xs ys
    | o => o
  | _, _ => .eq

/-- The row comes after the mark. -/
def Later (value : Int) (key : Key) (m : Mark) : Prop :=
  value > m.value ∨ (value = m.value ∧ compareKeys key m.key = .gt)

instance (v k m) : Decidable (Later v k m) := by unfold Later; infer_instance

/-! ## The SQL condition -/

/-- The expressions `Point::condition` writes. `col none` is the incremental
    column, `col (some i)` the `i`th key column. -/
inductive Cond where
  | gt (col : Nat) (lit : Int)
  | eq (col : Nat) (lit : Int)
  | isNull (col : Nat)
  | notNull (col : Nat)
  | or (a b : Cond)
  | and (a b : Cond)

/-- SQL's three-valued logic: `none` is UNKNOWN. -/
def or3 : Option Bool → Option Bool → Option Bool
  | some true, _ => some true
  | _, some true => some true
  | some false, some false => some false
  | _, _ => none

def and3 : Option Bool → Option Bool → Option Bool
  | some false, _ => some false
  | _, some false => some false
  | some true, some true => some true
  | _, _ => none

/-- `row` is the key values; column `i` of them. -/
def Cond.eval (row : Nat → Option Int) : Cond → Option Bool
  | .gt c v => (row c).map (fun x => decide (x > v))
  | .eq c v => (row c).map (fun x => decide (x = v))
  | .isNull c => some (row c).isNone
  | .notNull c => some (row c).isSome
  | .or a b => or3 (a.eval row) (b.eval row)
  | .and a b => and3 (a.eval row) (b.eval row)

/-- `after_key`, for the key columns numbered from `i`. -/
def afterKey : Nat → Key → Option Cond
  | _, [] => none
  | i, s :: rest =>
    let later := match s with | some v => Cond.gt i v | none => .notNull i
    let same := match s with | some v => Cond.eq i v | none => .isNull i
    some <| match afterKey (i + 1) rest with
      | some r => .or later (.and same r)
      | none => later

/-- The condition after a mark: column 0 is the incremental one, the key
    columns follow. -/
def condition (m : Mark) : Cond :=
  match afterKey 1 m.key with
  | some k => .or (.gt 0 m.value) (.and (.eq 0 m.value) k)
  | none => .gt 0 m.value

def Row.columns (r : Row) : Nat → Option Int
  | 0 => r.value
  | i + 1 => (r.key[i]?).join

/-- A `WHERE` clause keeps only rows for which it is true. -/
def Cond.keeps (c : Cond) (r : Row) : Prop := c.eval r.columns = some true

theorem or3_true (a b : Option Bool) :
    or3 a b = some true ↔ a = some true ∨ b = some true := by
  cases a with
  | none => cases b with
    | none => simp [or3]
    | some y => cases y <;> simp [or3]
  | some x => cases x <;> cases b with
    | none => simp [or3]
    | some y => cases y <;> simp [or3]

theorem and3_true (a b : Option Bool) :
    and3 a b = some true ↔ a = some true ∧ b = some true := by
  cases a with
  | none => cases b with
    | none => simp [and3]
    | some y => cases y <;> simp [and3]
  | some x => cases x <;> cases b with
    | none => simp [and3]
    | some y => cases y <;> simp [and3]

theorem compareOpt_eq_iff (a b : Option Int) : compareOpt a b = .eq ↔ a = b := by
  cases a <;> cases b <;> simp [compareOpt]
  split <;> simp <;> omega

theorem compareOpt_gt_iff (a b : Option Int) :
    compareOpt a b = .gt ↔
      match b with
      | some y => ∃ x, a = some x ∧ x > y
      | none => a.isSome = true := by
  cases a <;> cases b <;> simp [compareOpt]
  split
  · simp; omega
  · split <;> simp <;> omega

/-- The key part of the condition keeps exactly the keys Rust orders later. -/
theorem afterKey_exact (row : Nat → Option Int) :
    ∀ (saved key : Key) (i : Nat) (c : Cond),
      key.length = saved.length →
      (∀ j, j < key.length → row (i + j) = (key[j]?).join) →
      afterKey i saved = some c →
      (c.eval row = some true ↔ compareKeys key saved = .gt) := by
  intro saved
  induction saved with
  | nil => intro key i c _ _ h; simp [afterKey] at h
  | cons s rest ih =>
    intro key i c hlen hrow h
    cases key with
    | nil => simp at hlen
    | cons x xs =>
      have hx : row i = x := by simpa using hrow 0 (by simp)
      have hxs : ∀ j, j < xs.length → row (i + 1 + j) = (xs[j]?).join := by
        intro j hj
        have := hrow (j + 1) (by simp; omega)
        simpa [Nat.add_assoc, Nat.add_comm 1 j] using this
      have hlen' : xs.length = rest.length := by simpa using hlen
      -- "later" and "same" mean what `compareOpt` says.
      have later : ((match s with | some v => Cond.gt i v | none => .notNull i).eval row
          = some true) ↔ compareOpt x s = .gt := by
        rw [compareOpt_gt_iff]
        cases s <;> cases x <;> simp [Cond.eval, hx]
      have same : ((match s with | some v => Cond.eq i v | none => .isNull i).eval row
          = some true) ↔ compareOpt x s = .eq := by
        rw [compareOpt_eq_iff]
        cases s <;> cases x <;> simp [Cond.eval, hx]
      simp only [afterKey] at h
      cases hr : afterKey (i + 1) rest with
      | none =>
        have : rest = [] := by
          cases rest with
          | nil => rfl
          | cons _ _ => simp [afterKey] at hr
        subst this
        have : xs = [] := by simpa using hlen'
        subst this
        rw [hr] at h
        simp at h
        subst h
        rw [later]
        simp only [compareKeys]
        cases compareOpt x s <;> simp
      | some r =>
        rw [hr] at h
        simp at h
        subst h
        have := ih xs (i + 1) r hlen' hxs hr
        simp only [Cond.eval, or3_true, and3_true]
        rw [later, same, this]
        simp only [compareKeys]
        cases compareOpt x s <;> simp

/-- **CP02, CP03, CP07, CP10.** The condition keeps a row exactly when its
    column is not NULL and it comes after the mark in the order Hoppin picks
    the last row by, ties and NULL keys included. -/
theorem condition_exact (m : Mark) (r : Row) (h : r.key.length = m.key.length) :
    (condition m).keeps r ↔ ∃ v, r.value = some v ∧ Later v r.key m := by
  unfold Cond.keeps condition Later
  cases hk : afterKey 1 m.key with
  | none =>
    have : m.key = [] := by
      cases hm : m.key with
      | nil => rfl
      | cons _ _ => rw [hm] at hk; simp [afterKey] at hk
    have hr : r.key = [] := by simpa [this] using h
    cases hv : r.value <;> simp [Cond.eval, Row.columns, hv, this, hr, compareKeys]
  | some k =>
    have key := afterKey_exact r.columns m.key r.key 1 k h
      (fun j _ => by simp [Nat.add_comm 1 j, Row.columns]) hk
    simp only [Cond.eval, or3_true, and3_true]
    rw [key]
    cases hv : r.value <;> simp [Row.columns, hv]

/-- With `nulls-every-run`, rows with a NULL column are read too. -/
theorem nulls_every_run (m : Mark) (r : Row) (h : r.key.length = m.key.length) :
    (Cond.or (condition m) (.isNull 0)).keeps r ↔
      r.value = none ∨ ∃ v, r.value = some v ∧ Later v r.key m := by
  have := condition_exact m r h
  unfold Cond.keeps at this ⊢
  simp only [Cond.eval, or3_true]
  rw [this]
  cases hv : r.value <;> simp [Row.columns, hv]

/-! ## The row that is remembered -/

/-- `see`: a later row replaces the remembered one; NULL never does. -/
def see (last : Option Mark) (r : Row) : Option Mark :=
  match r.value with
  | none => last
  | some v =>
    match last with
    | none => some ⟨v, r.key⟩
    | some m => if Later v r.key m then some ⟨v, r.key⟩ else last

def pick (rows : List Row) : Option Mark := rows.foldl see none

/-- `next`: what is saved. The old mark stays when nothing was read, or when
    its column value is larger. -/
def next (old : Option Mark) (rows : List Row) : Option Mark :=
  match pick rows, old with
  | none, _ => old
  | some m, some o => if o.value > m.value then old else some m
  | some m, none => some m

/-- **CP06.** Nothing read keeps the mark. -/
theorem empty_keeps (old : Option Mark) : next old [] = old := rfl

/-- **CP01.** The saved column value never goes back. -/
theorem never_back (o : Mark) (rows : List Row) :
    ∃ m, next (some o) rows = some m ∧ o.value ≤ m.value := by
  unfold next
  cases pick rows with
  | none => exact ⟨o, rfl, Int.le_refl _⟩
  | some m =>
    simp only
    split
    · exact ⟨o, rfl, Int.le_refl _⟩
    · exact ⟨m, rfl, by omega⟩

/-- **CP08.** Rows with a NULL column change nothing. -/
theorem nulls_ignored (last : Option Mark) (key : Key) :
    see last ⟨none, key⟩ = last := rfl

/-! ## The remembered row is the largest, in whatever order rows arrive -/

theorem compareOpt_swap (a b : Option Int) : compareOpt a b = (compareOpt b a).swap := by
  cases a with
  | none => cases b <;> rfl
  | some x =>
    cases b with
    | none => rfl
    | some y =>
      simp only [compareOpt]
      by_cases h : x < y
      · have h₁ : ¬ y < x := by omega
        have h₂ : ¬ y = x := by omega
        simp [h, h₁, h₂, Ordering.swap]
      · by_cases e : x = y
        · subst e; simp [Ordering.swap, h]
        · have h₁ : y < x := by omega
          simp [h, e, h₁, Ordering.swap]

theorem compareOpt_trans {a b c : Option Int} (h : compareOpt a b = .gt)
    (k : compareOpt b c = .gt) : compareOpt a c = .gt := by
  rw [compareOpt_gt_iff] at *
  cases b <;> cases c <;> simp_all
  · obtain ⟨x, rfl, _⟩ := h; rfl
  · obtain ⟨x, rfl, _⟩ := h; exact ⟨x, rfl, by omega⟩

theorem compareKeys_swap : ∀ a b : Key, compareKeys a b = (compareKeys b a).swap
  | [], [] => rfl
  | [], _ :: _ => rfl
  | _ :: _, [] => rfl
  | x :: xs, y :: ys => by
    simp only [compareKeys]
    rw [compareOpt_swap x y]
    cases compareOpt y x <;> simp [Ordering.swap]
    exact compareKeys_swap xs ys

theorem compareKeys_eq : ∀ a b : Key, a.length = b.length → compareKeys a b = .eq → a = b
  | [], [], _, _ => rfl
  | x :: xs, y :: ys, len, h => by
    simp only [compareKeys] at h
    cases c : compareOpt x y <;> simp [c] at h
    rw [(compareOpt_eq_iff x y).1 c, compareKeys_eq xs ys (by simpa using len) h]

theorem compareKeys_trans : ∀ a b c : Key, a.length = b.length → b.length = c.length →
    compareKeys a b = .gt → compareKeys b c = .gt → compareKeys a c = .gt
  | [], _, _, _, _, h, _ => by simp [compareKeys] at h
  | _ :: _, [], _, l, _, _, _ => by simp at l
  | _ :: _, _ :: _, [], _, l, _, _ => by simp at l
  | x :: xs, y :: ys, z :: zs, l₁, l₂, h, k => by
    simp only [compareKeys] at h k ⊢
    cases xy : compareOpt x y <;> simp [xy] at h
    · have := (compareOpt_eq_iff x y).1 xy
      subst this
      cases yz : compareOpt x z <;> simp [yz] at k ⊢
      exact compareKeys_trans xs ys zs (by simpa using l₁) (by simpa using l₂) h k
    · cases yz : compareOpt y z <;> simp [yz] at k
      · have := (compareOpt_eq_iff y z).1 yz
        subst this
        simp [xy]
      · simp [compareOpt_trans xy yz]

/-- `m` is one of the marks, and none comes after it. -/
def Top (m : Mark) (marks : List Mark) : Prop :=
  m ∈ marks ∧ ∀ o ∈ marks, ¬ Later o.value o.key m

theorem later_trans {n : Nat} {a b c : Mark} (ha : a.key.length = n) (hb : b.key.length = n)
    (hc : c.key.length = n) (h : Later a.value a.key b) (k : Later b.value b.key c) :
    Later a.value a.key c := by
  unfold Later at *
  rcases h with h | ⟨h, hk⟩ <;> rcases k with k | ⟨k, kk⟩
  · left; omega
  · left; omega
  · left; omega
  · right
    exact ⟨by omega, compareKeys_trans _ _ _ (by omega) (by omega) hk kk⟩

theorem later_irrefl (m : Mark) : ¬ Later m.value m.key m := by
  have : compareKeys m.key m.key ≠ .gt := by
    intro h
    have := compareKeys_swap m.key m.key
    rw [h] at this
    simp [Ordering.swap] at this
  unfold Later
  rintro (h | ⟨_, h⟩)
  · omega
  · exact this h

/-- Two marks neither of which comes after the other are the same mark. -/
theorem neither_later {a b : Mark} (len : a.key.length = b.key.length)
    (h : ¬ Later a.value a.key b) (k : ¬ Later b.value b.key a) : a = b := by
  unfold Later at h k
  have value : a.value = b.value := by omega
  have key : compareKeys a.key b.key = .eq := by
    have h' : compareKeys a.key b.key ≠ .gt := fun g => h (Or.inr ⟨value, g⟩)
    have k' : compareKeys b.key a.key ≠ .gt := fun g => k (Or.inr ⟨value.symm, g⟩)
    rw [compareKeys_swap b.key a.key] at k'
    cases c : compareKeys a.key b.key <;> simp [c, Ordering.swap] at h' k' ⊢
  cases a; cases b
  simp only at value key len
  rw [value, compareKeys_eq _ _ len key]

/-- The marks of the rows with a value. -/
def marksOf (rows : List Row) : List Mark :=
  rows.filterMap (fun r => r.value.map (fun v => ⟨v, r.key⟩))

def better (last : Option Mark) (c : Mark) : Option Mark :=
  match last with
  | none => some c
  | some m => if Later c.value c.key m then some c else last

theorem pick_marks (rows : List Row) : pick rows = (marksOf rows).foldl better none := by
  suffices ∀ last, rows.foldl see last = (marksOf rows).foldl better last from this none
  induction rows with
  | nil => intro _; rfl
  | cons r rest ih =>
    intro last
    cases hv : r.value with
    | none => simpa [marksOf, hv, see] using ih last
    | some v =>
      have : see last r = better last ⟨v, r.key⟩ := by
        cases last <;> simp [see, better, hv]
      simpa [marksOf, hv, this] using ih (better last ⟨v, r.key⟩)

theorem fold_top (n : Nat) (marks : List Mark) :
    ∀ (seen : List Mark) (last m : Mark),
      (∀ o ∈ seen ++ marks, o.key.length = n) → Top last seen →
      marks.foldl better (some last) = some m → Top m (seen ++ marks) := by
  induction marks with
  | nil =>
    intro seen last m _ top h
    simp at h
    subst h
    simpa using top
  | cons c rest ih =>
    intro seen last m len top h
    have hc : c.key.length = n := len c (by simp)
    have hl : last.key.length = n := len last (List.mem_append_left _ top.1)
    have assoc : seen ++ c :: rest = (seen ++ [c]) ++ rest := by simp
    rw [assoc]
    rw [assoc] at len
    by_cases later : Later c.value c.key last
    · have h' : rest.foldl better (some c) = some m := by simpa [better, later] using h
      refine ih (seen ++ [c]) c m len ⟨by simp, ?_⟩ h'
      intro o ho
      rcases List.mem_append.1 ho with ho | ho
      · intro oc
        have hol : o.key.length = n := len o (by simp [ho])
        exact top.2 o ho (later_trans hol hc hl oc later)
      · simp at ho; subst ho; exact later_irrefl _
    · have h' : rest.foldl better (some last) = some m := by simpa [better, later] using h
      refine ih (seen ++ [c]) last m len ⟨List.mem_append_left _ top.1, ?_⟩ h'
      intro o ho
      rcases List.mem_append.1 ho with ho | ho
      · exact top.2 o ho
      · simp at ho; subst ho; exact later

/-- **CP04.** The remembered row is one that was read, and none read comes
    after it. -/
theorem pick_top (n : Nat) (rows : List Row) (len : ∀ r ∈ rows, r.key.length = n)
    (m : Mark) (h : pick rows = some m) : Top m (marksOf rows) := by
  have lens : ∀ o ∈ marksOf rows, o.key.length = n := by
    intro o ho
    simp only [marksOf, List.mem_filterMap] at ho
    obtain ⟨r, hr, e⟩ := ho
    cases hv : r.value <;> simp [hv] at e
    subst e
    exact len r hr
  rw [pick_marks] at h
  cases hm : marksOf rows with
  | nil => rw [hm] at h; simp at h
  | cons c rest =>
    rw [hm] at h lens
    have h' : rest.foldl better (some c) = some m := by simpa [better] using h
    exact fold_top n rest [c] c m (by simpa using lens)
      ⟨by simp, by intro o ho; simp at ho; subst ho; exact later_irrefl _⟩ h'

/-- **CP05.** The same rows in another order give the same mark. -/
theorem pick_any_order (n : Nat) (a b : List Row) (same : ∀ r, r ∈ a ↔ r ∈ b)
    (len : ∀ r ∈ a, r.key.length = n) (x y : Mark)
    (hx : pick a = some x) (hy : pick b = some y) : x = y := by
  have ta := pick_top n a len x hx
  have tb := pick_top n b (fun r hr => len r ((same r).2 hr)) y hy
  have marks : ∀ m, m ∈ marksOf a ↔ m ∈ marksOf b := by
    intro m
    simp only [marksOf, List.mem_filterMap, same]
  have keyLen : ∀ m ∈ marksOf a, m.key.length = n := by
    intro m hm
    simp only [marksOf, List.mem_filterMap] at hm
    obtain ⟨r, hr, e⟩ := hm
    cases hv : r.value <;> simp [hv] at e
    subst e
    exact len r hr
  have lx := keyLen x ta.1
  have ly := keyLen y ((marks y).2 tb.1)
  exact neither_later (by omega) (tb.2 x ((marks x).1 ta.1)) (ta.2 y ((marks y).2 tb.1))

end Hoppin.Checkpoint
