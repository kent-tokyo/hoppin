import Dimension

open Hoppin.Dimension

def nat (s : String) : IO Nat :=
  match s.toNat? with
  | some n => pure n
  | none => throw (IO.userError s!"number {s}")

/-- `a,b;c,d` -/
def lists (s : String) : IO (List (List Nat)) :=
  if s = "" then pure [] else (s.splitOn ";").mapM fun item => (item.splitOn ",").mapM nat

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [changes, refused, versions] := line.splitOn "\t"
      | throw (IO.userError s!"case {line}")
    let changes ← (← lists changes).mapM fun
      | [d, v] => pure (d, v)
      | _ => throw (IO.userError s!"change in {line}")
    let refused := (← lists refused).map (· == [1])
    let versions ← (← lists versions).mapM fun
      | [f, t, v] => pure ({ from_ := f, to := t, value := v } : Version)
      | _ => throw (IO.userError s!"version in {line}")
    unless rejected [] changes == refused ∧ run changes == versions do
      throw (IO.userError s!"mismatched: {line}; the model says {repr (run changes)}")
  IO.println s!"Checked {lines.size} histories"
  return 0
