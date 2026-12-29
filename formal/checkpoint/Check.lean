import Checkpoint

open Hoppin.Checkpoint

/-- The condition as `Point::condition` writes it. -/
def render : Cond → String
  | .gt c v => s!"{name c} > {v}"
  | .eq c v => s!"{name c} = {v}"
  | .isNull c => s!"{name c} IS NULL"
  | .notNull c => s!"{name c} IS NOT NULL"
  | .or a b => s!"({render a} OR {render b})"
  | .and a b => s!"({render a} AND {render b})"
where name : Nat → String
  | 0 => "at"
  | i + 1 => s!"k{i + 1}"

def number (s : String) : IO (Option Int) :=
  if s = "N" then pure none else
  match s.toInt? with
  | some n => pure (some n)
  | none => throw (IO.userError s!"number {s}")

/-- `value:key:key`, `N` for NULL. -/
def row (s : String) : IO Row := do
  match ← (s.splitOn ":").mapM number with
  | value :: key => pure ⟨value, key⟩
  | [] => throw (IO.userError s!"row {s}")

def mark (s : String) : IO (Option Mark) := do
  if s = "-" then return none
  let r ← row s
  let some v := r.value | throw (IO.userError s!"mark {s}")
  return some ⟨v, r.key⟩

def main (args : List String) : IO UInt32 := do
  let [file] := args | throw (IO.userError "expected case file")
  let lines ← IO.FS.lines file
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few cases: {lines.size}")
  for line in lines do
    match line.splitOn "\t" with
    | ["where", nulls, saved, actual] =>
      let some m ← mark saved | throw (IO.userError s!"case {line}")
      let c := condition m
      let c := if nulls = "1" then Cond.or c (.isNull 0) else c
      unless render c == actual do
        throw (IO.userError s!"mismatched: {line}; the model says {render c}")
    | ["next", old, rows, actual] =>
      let old ← mark old
      let rows ← if rows = "" then pure [] else (rows.splitOn ";").mapM row
      unless next old rows == (← mark actual) do
        throw (IO.userError s!"mismatched: {line}")
    | _ => throw (IO.userError s!"case {line}")
  IO.println s!"Checked {lines.size} checkpoint cases"
  return 0
