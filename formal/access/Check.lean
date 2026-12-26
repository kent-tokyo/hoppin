import Access

open Hoppin.Access

def segments (s : String) : List String := s.splitOn "/"

def pattern (s : String) : List Seg :=
  (segments s).map fun
    | "*" => .star
    | "**" => .globstar
    | n => .name n

def bit (b : Bool) : String := if b then "1" else "0"

/-- `trusted,parameter,pattern=vre+pattern=vre` -/
def role (s : String) : IO Role := do
  let [trusted, parameter, grants] := s.splitOn "," | throw (IO.userError s!"role {s}")
  let grants ← (grants.splitOn "+").mapM fun g => do
    let [p, bits] := g.splitOn "=" | throw (IO.userError s!"grant {g}")
    let [v, r, e] := bits.toList | throw (IO.userError s!"bits {bits}")
    pure { pattern := pattern p, can := ⟨v == '1', r == '1', e == '1'⟩ : Grant }
  pure { grants, parameters := [parameter], trusted := trusted == "1" }

def main (args : List String) : IO UInt32 := do
  let [roleFile, folderFile] := args | throw (IO.userError "expected two case files")
  let lines ← IO.FS.lines roleFile
  unless lines.size ≥ 10000 do throw (IO.userError s!"too few role cases: {lines.size}")
  for line in lines do
    let [path, roles, actual] := line.splitOn " " | throw (IO.userError s!"case {line}")
    let roles ← (roles.splitOn ";").mapM role
    let a := allowed roles (segments path)
    let expected := s!"{bit a.can.view}{bit a.can.run}{bit a.can.edit}{bit a.trusted}:\
      {",".intercalate a.parameters}"
    unless expected == actual do
      throw (IO.userError s!"mismatched: {line}; the model says {expected}")
  let folders ← IO.FS.lines folderFile
  unless folders.size ≥ 20 do throw (IO.userError s!"too few folder cases: {folders.size}")
  for line in folders do
    let [folder, path, actual] := line.splitOn " " | throw (IO.userError s!"case {line}")
    let waits := below (segments folder.toLower) (segments path.toLower)
    unless bit waits == actual do throw (IO.userError s!"mismatched: {line}")
  IO.println s!"Checked {lines.size} role cases and {folders.size} folder cases"
  return 0
