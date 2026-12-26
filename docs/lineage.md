# Lineage and dependencies

Hoppin reads the pipelines and workflows of a folder and shows how they depend on each other: which tables and files each one reads and writes, which definitions it runs, and which schedules start them. Nothing is run, and no table or data file is opened.

## Map page

In `hoppin serve`, open **Map**.

- **Data flow** shows tables, files and definitions, with arrows in the direction the data goes. Hover an arrow to see what happens: rows added, changed, deleted or replaced.
- **Job dependencies** leaves the tables and files out. A definition that writes what another reads is linked to it directly, together with workflow calls and schedules.
- Pick a box to see what a change there would affect and what it depends on.
- On a pipeline, give a step and a column under **Follow a column**. The column is traced back through the steps, then into the pipelines that write what it was read from. Across files, columns are matched by name.

The page is for administrators when [users](users.md) are kept.

## Command line

```sh
hoppin lineage                      # lines such as  load.hoppin.toml --append--> table sales
hoppin lineage --folder jobs --json
hoppin lineage --mermaid > map.md   # a diagram for Markdown
```

## What it cannot know

- A name set while running, such as a variable set by an earlier action or a file name taken from a column, is listed as unknown instead of guessed.
- SQL is read for the tables it names. Views, stored procedures and triggers are not followed.
- The web page reads relative paths from the folder `hoppin serve` works in, as runs started there do. `hoppin lineage` reads them from the folder of each file, as `hoppin run` does.
- Passwords in database addresses are not shown.
- A schedule keeps a copy of its definition. It is linked to the file with the same content, or to the only file with the same name.
