/-! Writing rows as CSV and reading them back
(`LineEncoder::write_line` in `crates/hoppin-csv/src/write.rs`). -/

namespace Hoppin.Csv

def quote : Char := '"'

def isEnd (c : Char) : Bool := c = '\n' || c = '\r'

def special (d c : Char) : Bool := c = d || c = quote || isEnd c

def esc : List Char → List Char
  | [] => []
  | c :: cs => if c = quote then quote :: quote :: esc cs else c :: esc cs

def field (d : Char) (f : List Char) : List Char :=
  if f.any (special d) then quote :: (esc f ++ [quote]) else f

def join (d : Char) : List (List Char) → List Char
  | [] => []
  | [f] => field d f
  | f :: g :: r => field d f ++ d :: join d (g :: r)

/-- A record of one empty field is quoted, or it would be a blank line. -/
def record (d : Char) (r : List (List Char)) : List Char :=
  (if r = [[]] then [quote, quote] else join d r) ++ ['\n']

def encode (d : Char) : List (List (List Char)) → List Char
  | [] => []
  | r :: rs => record d r ++ encode d rs

/-- Where the reader is inside a record. -/
inductive St | start | plain | quoted | closing

/-- `f` is the field so far and `r` the fields so far, both newest last
once reversed. Blank lines are skipped. -/
def dec (d : Char) : St → List Char → List (List Char) → List Char → List (List (List Char))
  | .start, _, [], [] => []
  | _, f, r, [] => [(f.reverse :: r).reverse]
  | .start, f, r, c :: cs =>
    if c = quote then dec d .quoted f r cs
    else if c = d then dec d .start [] (f.reverse :: r) cs
    else if isEnd c then
      if r = [] then dec d .start [] [] cs
      else (f.reverse :: r).reverse :: dec d .start [] [] cs
    else dec d .plain (c :: f) r cs
  | .plain, f, r, c :: cs =>
    if c = d then dec d .start [] (f.reverse :: r) cs
    else if isEnd c then (f.reverse :: r).reverse :: dec d .start [] [] cs
    else dec d .plain (c :: f) r cs
  | .quoted, f, r, c :: cs =>
    if c = quote then dec d .closing f r cs else dec d .quoted (c :: f) r cs
  | .closing, f, r, c :: cs =>
    if c = quote then dec d .quoted (quote :: f) r cs
    else if c = d then dec d .start [] (f.reverse :: r) cs
    else if isEnd c then (f.reverse :: r).reverse :: dec d .start [] [] cs
    else dec d .plain (c :: f) r cs

def decode (d : Char) (s : List Char) : List (List (List Char)) := dec d .start [] [] s

theorem plain_run (d : Char) (r : List (List Char)) (rest : List Char) :
    ∀ (f acc : List Char), (∀ c ∈ f, special d c = false) →
      dec d .plain acc r (f ++ rest) = dec d .plain (f.reverse ++ acc) r rest := by
  intro f
  induction f with
  | nil => simp
  | cons c cs ih =>
    intro acc h
    have hc := h c (by simp)
    simp only [special, Bool.or_eq_false_iff, decide_eq_false_iff_not] at hc
    simp only [List.cons_append, dec, if_neg hc.1.1, hc.2]
    rw [ih (c :: acc) (fun x hx => h x (by simp [hx]))]
    simp

theorem quoted_run (d : Char) (r : List (List Char)) (rest : List Char) :
    ∀ (f acc : List Char),
      dec d .quoted acc r (esc f ++ quote :: rest) = dec d .closing (f.reverse ++ acc) r rest := by
  intro f
  induction f with
  | nil => intro acc; simp [esc, dec]
  | cons c cs ih =>
    intro acc
    by_cases h : c = quote
    · simp only [esc, if_pos h, List.cons_append, dec, if_true]
      rw [ih]; simp [h]
    · simp only [esc, if_neg h, List.cons_append, dec]
      rw [ih]; simp

variable (d : Char) (hq : d ≠ quote) (he : isEnd d = false)
include hq he

/-- A field followed by the delimiter is read back. -/
theorem field_delim (f : List Char) (r : List (List Char)) (rest : List Char) :
    dec d .start [] r (field d f ++ d :: rest) = dec d .start [] (f :: r) rest := by
  unfold field
  split
  · simp only [List.cons_append, List.append_assoc, dec, if_true]
    rw [List.nil_append, quoted_run]
    simp [dec, hq]
  · rename_i h
    have h' : ∀ c ∈ f, special d c = false := by simpa using h
    cases f with
    | nil => simp [dec, hq]
    | cons c cs =>
      have hc := h' c (by simp)
      simp only [special, Bool.or_eq_false_iff, decide_eq_false_iff_not] at hc
      simp only [List.cons_append, dec, if_neg hc.1.2, if_neg hc.1.1, hc.2]
      simp only [Bool.false_eq_true, if_false]
      rw [plain_run d r _ cs [c] (fun x hx => h' x (by simp [hx]))]
      simp [dec]

/-- The last field of a record ends it. -/
theorem field_end (f : List Char) (r : List (List Char)) (rest : List Char)
    (h0 : f ≠ [] ∨ r ≠ []) :
    dec d .start [] r (field d f ++ '\n' :: rest)
      = (f :: r).reverse :: dec d .start [] [] rest := by
  have hnq : ('\n' : Char) ≠ quote := by decide
  have hnd : ('\n' : Char) ≠ d := by
    intro h; subst h; simp [isEnd] at he
  have hne : isEnd '\n' = true := by decide
  unfold field
  split
  · simp only [List.cons_append, List.append_assoc, dec, if_true]
    rw [List.nil_append, quoted_run]
    simp [dec, hnq, hnd, hne]
  · rename_i h
    have h' : ∀ c ∈ f, special d c = false := by simpa using h
    cases f with
    | nil =>
      have hr : r ≠ [] := by simpa using h0
      simp [dec, hnq, hnd, hne, hr]
    | cons c cs =>
      have hc := h' c (by simp)
      simp only [special, Bool.or_eq_false_iff, decide_eq_false_iff_not] at hc
      simp only [List.cons_append, dec, if_neg hc.1.2, if_neg hc.1.1, hc.2]
      simp only [Bool.false_eq_true, if_false]
      rw [plain_run d r _ cs [c] (fun x hx => h' x (by simp [hx]))]
      simp [dec, hnd, hne]

theorem join_run (rest : List Char) :
    ∀ (row r : List (List Char)), row ≠ [] → (row ≠ [[]] ∨ r ≠ []) →
      dec d .start [] r (join d row ++ '\n' :: rest)
        = (r.reverse ++ row) :: dec d .start [] [] rest := by
  intro row
  induction row with
  | nil => simp
  | cons f t ih =>
    intro r _ h
    cases t with
    | nil =>
      have h0 : f ≠ [] ∨ r ≠ [] := by
        cases h with
        | inl h => exact Or.inl (fun e => h (by rw [e]))
        | inr h => exact Or.inr h
      simp [join, field_end d hq he f r rest h0]
    | cons g u =>
      simp only [join, List.append_assoc, List.cons_append]
      rw [field_delim d hq he, ih (f :: r) (by simp) (Or.inr (by simp))]
      simp

/-- Reading what was written gives the same rows, for any delimiter that
is neither a quote nor a line break, and any characters in the fields. -/
theorem decode_encode :
    ∀ rows : List (List (List Char)), (∀ r ∈ rows, r ≠ []) →
      decode d (encode d rows) = rows := by
  intro rows
  induction rows with
  | nil => simp [decode, encode, dec]
  | cons row rows ih =>
    intro h
    have hrow := h row (by simp)
    have ih := ih (fun r hr => h r (by simp [hr]))
    unfold decode at ih ⊢
    simp only [encode, record, List.append_assoc, List.cons_append, List.nil_append]
    split
    · rename_i e
      have hne : ('\n' : Char) ≠ d := by
        intro h; subst h; simp [isEnd] at he
      have h1 : ('\n' : Char) ≠ quote := by decide
      have h2 : isEnd '\n' = true := by decide
      simp [dec, h1, h2, hne, ih, e]
    · rename_i e
      rw [join_run d hq he _ row [] hrow (Or.inl e)]
      simp [ih]

end Hoppin.Csv
