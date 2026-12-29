import Join

open Hoppin.Join

def rows (s : String) : IO (List Row) := do
  if s = "" then return []
  let keys ← (s.splitOn ",").mapM fun n =>
    match n.toNat? with
    | some n => pure n
    | none => throw (IO.userError s!"key {n}")
  return keys.zipIdx

def side : Option Nat → String
  | none => "-"
  | some n => toString n

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 3000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [how, left, right, actual] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let out := join (how = "left" || how = "full") (how = "right" || how = "full")
      (← rows left) (← rows right)
    let model := " ".intercalate (out.map fun p => s!"{side p.1}:{side p.2}")
    unless model == actual do
      throw (IO.userError s!"mismatched: {line} model {model}")
  IO.println s!"Checked {lines.size} joins"
  return 0
