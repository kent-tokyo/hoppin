# Versions of definitions

`hoppin serve` keeps earlier versions of the pipelines and workflows in its folder, so you can see who changed what and go back.

A version is kept each time the Web UI saves a definition (a new file, a save, a tag change, a restore), with the time and, where [users](users.md) are kept, the user. A change made in another program is kept when it is next noticed: before the Web UI saves over it, or when the versions are opened. Changes made in between are one version.

## Compare and restore

In **Library**, the clock button on a row opens its versions. For each one:

- **Changes in this version** compares it with the one before: steps added, removed and changed (with the settings), links, parameters, name, description and tags, and the changed lines.
- **Difference from now** compares it with the file as it is.
- **Restore this version** writes it back to the file. The restore is itself a new version, so it can be undone.

## What is kept

- In the run history file (`.hoppin/history.sqlite`), up to 100 versions of each file, at most 1 MiB each. `hoppin serve --no-history` keeps none.
- Passwords and tokens written into a definition are never stored. A restore takes them from the file as it is now. If a version holds a password in a setting the current file no longer has, write it anew. A file restored this way is rewritten without hand-written comments.
- Hoppin definitions (`.toml`) only, not Apache Hop files.
- A moved file keeps its versions. A file renamed outside the Web UI starts afresh.

The versions are for administrators when users are kept.
