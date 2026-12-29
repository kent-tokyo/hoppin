import Keys

open Hoppin.Keys

/-- Comma-separated code points. -/
def text (s : String) : IO (List Char) :=
  if s = "" then pure [] else
  (s.splitOn ",").mapM fun n =>
    match n.toNat? with
    | some n => pure (Char.ofNat n)
    | none => throw (IO.userError s!"code {n}")

/-- A value is its type letter followed by its text. -/
def item (s : String) : IO Item := do
  match ← text s with
  | tag :: body =>
    if h : tag ≠ sep then return ⟨tag, body, h⟩
    else throw (IO.userError s!"tag in {s}")
  | [] => throw (IO.userError "empty value")

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [values, actual] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let values ← if values = "" then pure [] else (values.splitOn ";").mapM item
    unless encode values == (← text actual) do
      throw (IO.userError s!"mismatched: {line}")
  IO.println s!"Checked {lines.size} keys"
  return 0
