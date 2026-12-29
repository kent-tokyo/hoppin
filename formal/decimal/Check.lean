import Decimal

open Hoppin.Decimal

def digits (s : List Char) : IO (List (Fin 10)) :=
  s.mapM fun c =>
    if h : c.isDigit ∧ c.toNat - 48 < 10 then pure ⟨c.toNat - 48, h.2⟩
    else throw (IO.userError s!"digit {c}")

def parse (s : String) : IO Num := do
  let (negative, rest) := match s.toList with
    | '-' :: rest => (true, rest)
    | '+' :: rest => (false, rest)
    | rest => (false, rest)
  let int := rest.takeWhile (· != '.')
  let frac := (rest.dropWhile (· != '.')).drop 1
  return ⟨negative, ← digits int, ← digits frac⟩

/-- As `canonical` writes it. -/
def render (n : Num) : String :=
  let text (l : List (Fin 10)) := String.ofList (l.map fun d => Char.ofNat (48 + d.val))
  (if n.negative then "-" else "") ++ (if n.int.isEmpty then "0" else text n.int) ++
    (if n.frac.isEmpty then "" else "." ++ text n.frac)

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    let [a, b, ca, cb, order] := line.splitOn "\t" | throw (IO.userError s!"case {line}")
    let x ← parse a
    let y ← parse b
    let left := units x * (10 ^ y.frac.length : Nat)
    let right := units y * (10 ^ x.frac.length : Nat)
    let expected := if left < right then "-1" else if left = right then "0" else "1"
    unless render (canon x) == ca ∧ render (canon y) == cb ∧ expected == order do
      throw (IO.userError
        s!"mismatched: {line}; the model says {render (canon x)} {render (canon y)} {expected}")
  IO.println s!"Checked {lines.size} decimal pairs"
  return 0
