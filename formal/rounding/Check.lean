import Rounding

open Hoppin.Rounding

def parseMode : String → Option Mode
  | "round" => some .halfAway
  | "round_half_even" => some .halfEven
  | "round_up" => some .up
  | "round_down" => some .down
  | "hop_round" => some .halfUp
  | _ => none

/-- A line is `function units scale places result`: the number is
    `units / 10^scale`, and `result` is the answer in units of `10^-scale`. -/
def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [f, units, scale, places, actual] := line.splitOn " "
      | throw (IO.userError s!"case {line}")
    let some mode := parseMode f | throw (IO.userError s!"function {f}")
    let some n := units.toInt? | throw (IO.userError s!"units {units}")
    let some scale := scale.toInt? | throw (IO.userError s!"scale {scale}")
    let some places := places.toInt? | throw (IO.userError s!"places {places}")
    let k := (scale - places).toNat
    let expected := if k = 0 then n else round mode (10 ^ k) n * (10 ^ k : Nat)
    unless some expected == actual.toInt? do
      throw (IO.userError s!"mismatched: {line}; the model says {expected}")
  IO.println s!"Checked {lines.size} rounding cases"
  return 0
