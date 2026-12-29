import Gate

open Hoppin.Gate

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 6000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [kind, n, d, t, places, stopped] := line.splitOn "\t"
      | throw (IO.userError s!"case {line}")
    let some n := n.toNat? | throw (IO.userError line)
    let some d := d.toNat? | throw (IO.userError line)
    let some t := t.toNat? | throw (IO.userError line)
    let some places := places.toNat? | throw (IO.userError line)
    unless toString (fails (kind = "max") n d t places) == stopped do
      throw (IO.userError s!"mismatched: {line}")
  IO.println s!"Checked {lines.size} quality-gate limits"
  return 0
