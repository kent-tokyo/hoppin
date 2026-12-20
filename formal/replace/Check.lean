import Replace

open Hoppin.Replace

private def row (p v : Nat) : Row := ⟨p, v⟩
private def makeOld (mask : Nat) : List Row :=
  [row 202610 0] ++ (if mask.testBit 2 then [row 202610 0] else []) ++
  [row 202611 1, row 202611 2]
private def makeLeft (mask : Nat) : List Row :=
  [row 202611 3] ++ (if mask.testBit 0 then [row 202611 3] else [])
private def makeRight (mask : Nat) : List Row :=
  [row 202612 4] ++ (if mask.testBit 1 then [row 202612 4] else [])
private def expected (mask : Nat) (phase : String) : Option (List Row) :=
  let old := makeOld mask
  let left := replacement (· == 202611) old (makeLeft mask)
  match phase with
  | "old" => some old
  | "left" => some left
  | "both" => some (replacement (· == 202612) left (makeRight mask))
  | _ => none

private def parseRow (s : String) : Option Row := do
  let [p, v] := s.splitOn ":" | none
  return row (← p.toNat?) (← v.toNat?)

private def equalBag (a b : List Row) : Bool :=
  a.length == b.length && (a ++ b).all (fun r => a.count r == b.count r)

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size == 24 do throw (IO.userError s!"expected 24 results, got {lines.size}")
  for i in [:lines.size] do
    let rawMask :: phase :: rawRows := lines[i]!.trimAscii.toString.splitOn " "
      | throw (IO.userError s!"invalid case {i}")
    let some mask := rawMask.toNat? | throw (IO.userError "invalid mask")
    let some actual := rawRows.mapM parseRow | throw (IO.userError "invalid rows")
    let some reference := expected mask phase | throw (IO.userError "invalid phase")
    unless mask < 8 && equalBag reference actual do
      throw (IO.userError s!"case {i} mismatched: {lines[i]!}")
  IO.println s!"Checked {lines.size} SQLite row multisets"
  return 0
