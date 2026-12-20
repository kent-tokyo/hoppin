# Git status for definitions

Run this inside a Git worktree (Git must be installed):

```sh
hoppin git status
hoppin git status --folder pipelines --json
```

The command reports changed and untracked definition **candidates** below the selected folder. It recognizes `.toml`, `.hpl`, `.hwf`, `.ktr`, and `.kjb` (case-insensitively), excluding `Cargo.toml`. It filters by file name, not content: other TOML files may appear, and definitions with other extensions are not included. Ignored files and unchanged files are not listed. Git determines rename detection and the effect of the selected folder; a rename crossing the folder boundary can appear as an addition or deletion.

Paths are relative to the worktree root. The two status characters are Git porcelain v1's index and worktree codes (`M`, `A`, `D`, `R`, etc.); `??` is untracked. Renames include the previous path. Text output quotes names so spaces, newlines and Unicode are unambiguous. JSON output contains `worktree` and `files`, with each file's `path`, optional `previous_path`, `index`, and `worktree` status. Non-UTF-8 matching paths cause an error rather than being silently altered. An empty result means no matching changes, not that the whole repository is clean.

The command only queries Git: it does not stage, commit, or edit files. `GIT_OPTIONAL_LOCKS=0` disables Git's optional index refresh, and the selected folder determines the repository even when Git plumbing environment variables are present. The command reads local Git configuration, as ordinary Git commands do. It does not yet provide commit, diff, or a web interface.
