import Std

private def selectedDays : Array Nat := #[119721, 119722, 119723, 119781, 119782,
  119783, 119784, 120147, 120148, 120149, 120453, 120454, 120455, 120456]

def expected (mask day : Nat) : Bool := Id.run do
  for i in [:selectedDays.size] do
    if mask.testBit i && selectedDays[i]! == day then return true
  return false

def covered (ranges : List (Nat × Nat)) (day : Nat) : Bool :=
  ranges.any fun (start, end_) => start ≤ day && day < end_

private def parseRange (s : String) : Option (Nat × Nat) := do
  let [a, b] := s.splitOn "," | none
  return (← a.toNat?, ← b.toNat?)

private def checkLine (line : String) : Bool := Id.run do
  let head :: tail := line.trimAscii.toString.splitOn " " | return false
  let some mask := head.toNat? | return false
  let some ranges := tail.mapM parseRange | return false
  if mask ≥ 2^selectedDays.size then return false
  -- Every selected day and every range boundary and neighbour must agree.
  let probes := selectedDays.toList ++ ranges.flatMap fun (a, b) =>
    [a - 1, a, a + 1, b - 1, b, b + 1]
  return probes.all fun day => expected mask day == covered ranges day

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  if lines.size != 16384 then throw (IO.userError s!"expected 16384 cases, got {lines.size}")
  for i in [:lines.size] do
    if !checkLine lines[i]! then throw (IO.userError s!"case {i} failed: {lines[i]!}")
  IO.println s!"Checked {lines.size} period cases"
  return 0
