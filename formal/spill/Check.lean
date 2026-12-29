import Spill

open Hoppin.Spill

def int (s : String) : IO (Option Int) :=
  if s = "N" then pure none else
  match s.toInt? with
  | some n => pure (some n)
  | none => throw (IO.userError s!"number {s}")

def text : Option Int → String
  | none => "N"
  | some n => toString n

/-- The groups of the rows held in memory, in key order, as Hoppin writes
    them. -/
def expected (rows : List (Nat × Option Int)) : String :=
  let keys := (rows.map Prod.fst).foldl
    (fun seen k => if seen.contains k then seen else seen ++ [k]) []
  let line (k : Nat) :=
    let s := summary ((rows.filter (·.1 == k)).map Prod.snd)
    let concat :=
      if s.values.isEmpty then "N" else "+".intercalate (s.values.map toString)
    ",".intercalate [toString k, toString (count s), text (sum s), text (min s),
      text (max s), text (first s), text (last s), concat]
  ";".intercalate ((keys.mergeSort fun a b => decide (a ≤ b)).map line)

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [rows, actual] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let rows ← if rows = "" then pure [] else (rows.splitOn ";").mapM fun row => do
      let [k, v] := row.splitOn "," | throw (IO.userError s!"row {row}")
      let some k := k.toNat? | throw (IO.userError s!"key {k}")
      pure (k, ← int v)
    unless expected rows == actual do
      throw (IO.userError s!"mismatched: {line}; the model says {expected rows}")
  IO.println s!"Checked {lines.size} spilled groupings"
  return 0
