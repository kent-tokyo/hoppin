import Upsert

open Hoppin.Upsert

def rows (s : String) : IO (List Row) := do
  if s = "" then return []
  (s.splitOn " ").mapM fun r => do
    let [k, v] := r.splitOn ":" | throw (IO.userError s!"row {r}")
    let some v := v.toNat? | throw (IO.userError s!"row {r}")
    return (k.toNat?, v)

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 1500 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [before, input, first, second] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let once := upsert (← rows before) (← rows input)
    let twice := upsert once (← rows input)
    unless once == (← rows first) && twice == (← rows second) do
      throw (IO.userError s!"mismatched: {line}")
  IO.println s!"Checked {lines.size} upserts"
  return 0
