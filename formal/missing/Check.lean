import Missing

open Hoppin.Missing

def parsePolicy : String → Option Policy
  | "error" => some .error
  | "skip" => some .skip
  | "delete" => some .delete
  | _ => none

def expected (p : Policy) (mask : Nat) : String := Id.run do
  let missing := mask != 63
  let mut result := ""
  for i in [:6] do
    match action p missing true (mask.testBit i) with
    | none => return "error"
    | some .preserve => result := result ++ "P"
    | some .load => result := result ++ "L"
    | some .clear => result := result ++ "C"
  return result

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size == 192 do throw (IO.userError s!"expected 192 cases, got {lines.size}")
  for i in [:lines.size] do
    let [rawPolicy, rawMask, actual] := lines[i]!.trimAscii.toString.splitOn " "
      | throw (IO.userError s!"invalid case {i}")
    let some policy := parsePolicy rawPolicy | throw (IO.userError "invalid policy")
    let some mask := rawMask.toNat? | throw (IO.userError "invalid mask")
    unless mask < 64 && expected policy mask == actual do
      throw (IO.userError s!"case {i} mismatched: {lines[i]!}; expected {expected policy mask}")
  IO.println s!"Checked {lines.size} missing-policy cases"
  return 0
