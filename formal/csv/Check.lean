import Csv

open Hoppin.Csv

/-- Comma-separated code points. -/
def text (s : String) : IO (List Char) :=
  if s = "" then pure [] else
  (s.splitOn ",").mapM fun n =>
    match n.toNat? with
    | some n => pure (Char.ofNat n)
    | none => throw (IO.userError s!"code {n}")

def table (s : String) : IO (List (List (List Char))) :=
  (s.splitOn "|").mapM fun r => (r.splitOn ";").mapM text

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [delimiter, rows, written] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let some d := delimiter.toNat? | throw (IO.userError s!"case {line}")
    let d := Char.ofNat d
    let rows ← table rows
    let written ← text written
    unless encode d rows == written && decode d written == rows do
      throw (IO.userError s!"mismatched: {line}")
  IO.println s!"Checked {lines.size} CSV files"
  return 0
