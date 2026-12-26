# Access verification

`formal/access/run.sh` proves a model of who may do what with a file in
`hoppin serve` with Lean 4, and compares the model with the Rust functions.

Proved, for any number of roles and grants:

- without a grant that covers the file, nothing is allowed
- a parameter may be given only through a role that may run the file
- trust is given only by a trusted role that may change the file
- whoever may change a file may see it
- only what is inside a folder waits for approval, not a name that merely
  starts the same way

The comparison covers a fixed set of patterns, paths and pairs of roles
(about 12,000 cases) and of folders. It does not prove the Rust code, the
routes that call these functions, or sessions and passwords.

`python3 formal/access/mutations.py` puts five mistakes into the Rust source
and requires the comparison to find each. Run it in a disposable checkout.
