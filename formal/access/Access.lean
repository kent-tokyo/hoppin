/-!
What the roles of a user add up to for one file
(`allowed` in crates/hoppin-server/src/users.rs), and which files wait for
approval (`Rules::covers` in approval.rs). Paths are lists of names.
-/
namespace Hoppin.Access

/-- One part of a grant's pattern. -/
inductive Seg where
  | name (n : String)
  | star      -- `*`: any one name that does not start with a dot
  | globstar  -- `**`: any number of such names

def hidden (n : String) : Bool := n.startsWith "."

/-- `f` of the path, or of what is left after leaving out some leading names
    that do not start with a dot. -/
def skipping (f : List String → Bool) : List String → Bool
  | [] => f []
  | m :: path => f (m :: path) || (!hidden m && skipping f path)

/-- Whether a pattern covers a path. -/
def covers : List Seg → List String → Bool
  | [], path => path.isEmpty
  | .name n :: rest, path =>
    match path with
    | m :: path => n == m && covers rest path
    | [] => false
  | .star :: rest, path =>
    match path with
    | m :: path => !hidden m && covers rest path
    | [] => false
  | .globstar :: rest, path => skipping (covers rest) path

structure Can where
  view : Bool := false
  run : Bool := false
  edit : Bool := false
  deriving DecidableEq, Repr

def Can.or (a b : Can) : Can :=
  ⟨a.view || b.view, a.run || b.run, a.edit || b.edit⟩

structure Grant where
  pattern : List Seg
  can : Can

structure Role where
  grants : List Grant
  parameters : List String
  trusted : Bool

structure Allowed where
  can : Can := {}
  parameters : List String := []
  trusted : Bool := false

def Role.can (r : Role) (path : List String) : Can :=
  (r.grants.filter (fun g => covers g.pattern path)).foldl (fun c g => c.or g.can) {}

def add (path : List String) (sum : Allowed) (r : Role) : Allowed :=
  let can := r.can path
  { can := sum.can.or can
    parameters := if can.run then sum.parameters ++ r.parameters else sum.parameters
    trusted := sum.trusted || (can.edit && r.trusted) }

def madeWhole (c : Can) : Can := { c with view := c.view || c.edit }

def allowed (roles : List Role) (path : List String) : Allowed :=
  let sum := roles.foldl (add path) {}
  { sum with can := madeWhole sum.can }

/-! ## Proofs -/

/-- A role none of whose grants covers the path. -/
def Silent (path : List String) (r : Role) : Prop :=
  ∀ g ∈ r.grants, covers g.pattern path = false

theorem silent_can {path r} (h : Silent path r) : r.can path = {} := by
  have : r.grants.filter (fun g => covers g.pattern path) = [] := by
    simp only [List.filter_eq_nil_iff]
    intro g hg
    simp [h g hg]
  simp [Role.can, this]

/-- Without a grant that covers the file, nothing is allowed. -/
theorem no_grant_no_right (roles : List Role) (path : List String)
    (h : ∀ r ∈ roles, Silent path r) :
    (allowed roles path).can = {} ∧ (allowed roles path).parameters = [] ∧
      (allowed roles path).trusted = false := by
  have key : roles.foldl (add path) {} = ({} : Allowed) := by
    induction roles with
    | nil => rfl
    | cons r rest ih =>
      have hr := silent_can (h r (by simp))
      have : add path {} r = ({} : Allowed) := by simp [add, hr, Can.or]
      simp only [List.foldl_cons, this]
      exact ih (fun r hr => h r (by simp [hr]))
  simp [allowed, key, madeWhole]

/-- What a sum of roles has, one of the roles gave. -/
theorem fold_sources (roles : List Role) (path : List String) (start : Allowed) :
    let sum := roles.foldl (add path) start
    (sum.can.run = true → start.can.run = true ∨ ∃ r ∈ roles, (r.can path).run = true) ∧
    (sum.can.edit = true → start.can.edit = true ∨ ∃ r ∈ roles, (r.can path).edit = true) ∧
    (sum.trusted = true →
      start.trusted = true ∨ ∃ r ∈ roles, (r.can path).edit = true ∧ r.trusted = true) ∧
    (∀ p ∈ sum.parameters,
      p ∈ start.parameters ∨ ∃ r ∈ roles, (r.can path).run = true ∧ p ∈ r.parameters) := by
  induction roles generalizing start with
  | nil => simp
  | cons r rest ih =>
    obtain ⟨hrun, hedit, htrust, hparam⟩ := ih (add path start r)
    refine ⟨?_, ?_, ?_, ?_⟩
    · intro h
      rcases hrun h with h | ⟨x, hx, h⟩
      · simp only [add, Can.or, Bool.or_eq_true] at h
        rcases h with h | h
        · exact .inl h
        · exact .inr ⟨r, by simp, h⟩
      · exact .inr ⟨x, by simp [hx], h⟩
    · intro h
      rcases hedit h with h | ⟨x, hx, h⟩
      · simp only [add, Can.or, Bool.or_eq_true] at h
        rcases h with h | h
        · exact .inl h
        · exact .inr ⟨r, by simp, h⟩
      · exact .inr ⟨x, by simp [hx], h⟩
    · intro h
      rcases htrust h with h | ⟨x, hx, h⟩
      · simp only [add, Bool.or_eq_true, Bool.and_eq_true] at h
        rcases h with h | h
        · exact .inl h
        · exact .inr ⟨r, by simp, h⟩
      · exact .inr ⟨x, by simp [hx], h⟩
    · intro p h
      rcases hparam p h with h | ⟨x, hx, h⟩
      · simp only [add] at h
        split at h
        · rename_i canRun
          rcases List.mem_append.mp h with h | h
          · exact .inl h
          · exact .inr ⟨r, by simp, canRun, h⟩
        · exact .inl h
      · exact .inr ⟨x, by simp [hx], h⟩

/-- A parameter may be given only through a role that may run the file. -/
theorem parameter_needs_running_role (roles : List Role) (path : List String) (p : String)
    (h : p ∈ (allowed roles path).parameters) :
    ∃ r ∈ roles, (r.can path).run = true ∧ p ∈ r.parameters := by
  have := (fold_sources roles path {}).2.2.2 p h
  simpa using this

/-- Trust is given only by a trusted role that may change the file. -/
theorem trust_needs_editing_role (roles : List Role) (path : List String)
    (h : (allowed roles path).trusted = true) :
    ∃ r ∈ roles, (r.can path).edit = true ∧ r.trusted = true := by
  have := (fold_sources roles path {}).2.2.1 h
  simpa using this

/-- Whoever may change a file may see it. -/
theorem edit_implies_view (roles : List Role) (path : List String)
    (h : (allowed roles path).can.edit = true) : (allowed roles path).can.view = true := by
  simp only [allowed, madeWhole] at h ⊢
  simp [h]

/-! ## Folders whose changes wait for approval -/

/-- The file is below the folder. -/
def below : List String → List String → Bool
  | [], _ :: _ => true
  | f :: folder, p :: path => f == p && below folder path
  | _, _ => false

/-- Only what is inside the folder waits: a name that merely starts alike
    (`prod` and `production`) does not. -/
theorem below_is_a_proper_prefix (folder path : List String)
    (h : below folder path = true) : ∃ rest, rest ≠ [] ∧ path = folder ++ rest := by
  induction folder generalizing path with
  | nil =>
    cases path with
    | nil => simp [below] at h
    | cons p ps => exact ⟨p :: ps, by simp, rfl⟩
  | cons f fs ih =>
    cases path with
    | nil => simp [below] at h
    | cons p ps =>
      simp only [below, Bool.and_eq_true, beq_iff_eq] at h
      obtain ⟨rest, ne, eq⟩ := ih ps h.2
      exact ⟨rest, ne, by simp [h.1, eq]⟩

end Hoppin.Access
