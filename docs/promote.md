# Moving between environments

The **Move between environments** page of the Web UI (under **More**) takes definitions from one `hoppin serve` to another, for example from development to test and then to production.

## Make a bundle

Choose files and select **Download bundle**. The bundle also holds the files they run, directly or through others. A file that is missing, outside the folder, or cannot be read is named under the button and left out.

A bundle holds Hoppin definitions (`.toml`) only. Data files, schedules, users and saved connections are not moved. Passwords written into a definition are hidden in the bundle.

## Apply a bundle

Open the bundle on the other server. Before anything is written, the page shows for each file:

- whether it is new, changed or the same, with the lines that differ
- parameters and `${NAME}` values that have nothing to fill them here
- what the [design check](design-check.md) finds

With **Keep the parameter values of this server** (on by default), a parameter that the file here already has keeps its value, so each environment keeps its own database or folder names. A hidden password is taken from the file already here. A new file that would need one is refused: write passwords as parameters such as `${SALES_PASSWORD}`.

**Apply** writes all the files or none of them. It is refused if a file changed after you looked. What is replaced stays as a [version](versions.md), and the [audit log](audit.md) records the change.

If any changed file is in a folder that needs [approval](approvals.md), nothing is written yet: the whole bundle waits, including files outside that folder, and one approval writes all of it.

With [users](users.md), only administrators can move definitions.
